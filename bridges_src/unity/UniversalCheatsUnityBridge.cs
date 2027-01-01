using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Net.WebSockets;
using System.Reflection;
using System.Runtime.Serialization.Json;
using System.Threading;
using System.Threading.Tasks;
using System.Xml;
using BepInEx;
using UnityEngine;
using UnityEngine.SceneManagement;
#if NET6_0
using BepInEx.Unity.IL2CPP;
using Il2CppInterop.Runtime;
using Ref = System.IntPtr;
#else
using Ref = System.Object;
#endif

namespace UniversalCheats
{
    [BepInPlugin("io.github.gakomi.universalcheats", "UniversalCheats", "0.3.6")]
#if NET6_0
    public sealed class Plugin : BasePlugin
    {
        // An exception here would disable the plugin, but must not stop the game.
        public override void Load()
        {
            try { if (Bridge.Enabled) AddComponent<Driver>(); }
            catch (Exception e) { Log.LogError("UniversalCheats could not start: " + e); }
        }
    }

    public sealed class Driver : MonoBehaviour
    {
        public Driver(IntPtr pointer) : base(pointer) { }
#else
    public sealed class Plugin : BaseUnityPlugin
    {
        public void Awake() => Driver.Create();
    }

    // Some games destroy the object of BepInEx, with every plugin on it, before
    // the first Update. This one is hidden from them, and replaced if it goes.
    public sealed class Driver : MonoBehaviour
    {
        private static bool quitting;
        public static void Create()
        {
            if (!Bridge.Enabled || quitting) return;
            var holder = new GameObject("UniversalCheats") { hideFlags = HideFlags.HideAndDontSave };
            DontDestroyOnLoad(holder);
            holder.AddComponent<Driver>();
        }

        private static Bridge bridge;
        public void Awake() => Guard(() => { if (bridge == null) bridge = new Bridge(); });
        public void OnApplicationQuit() => Guard(() => { quitting = true; bridge?.Stop(); });
        public void OnDestroy() => Guard(Create);
#endif
#if NET6_0
        private Bridge bridge;
        public void Awake() => Guard(() => { if (Bridge.Enabled) bridge = new Bridge(); });
        public void OnApplicationQuit() => Guard(() => bridge?.Stop());
        public void OnDestroy() => Guard(() => bridge?.Stop());
#endif
        public void Update() => Guard(() => bridge?.Tick());

        private static string failure;
#if NET6_0
        [Il2CppInterop.Runtime.Attributes.HideFromIl2Cpp]
#endif
        private static void Guard(Action action)
        {
            try { action(); }
            catch (Exception e)
            {
                // Update runs every frame. Report each problem once.
                if (failure == e.Message) return;
                failure = e.Message;
                Console.WriteLine("UniversalCheats: " + e);
            }
        }
    }

    // Keep Unity calls on Update. The transport only sees immutable snapshots
    // and commands, never UnityEngine.Object references.
    public sealed class Row
    {
        public string id, group, owner, name, kind, value, previous;
        public string className = "";
        public int instance;
        public bool gone;
    }

    public sealed class Snapshot
    {
        public float scale;
        public Row[] rows;
        public string message;
        public int matches;
        public bool searching, can_back;
        public Report scan;
    }

    /// How a scan went, as in src/scan.rs of the trainer.
    public sealed class Report
    {
        public string engine, run, scope = "field", mode = "exact";
        public int generation, objects, lost, done, total;
        public long time;
        public bool cut;
        public Report With(int nowDone, int nowTotal)
        {
            var copy = (Report)MemberwiseClone();
            copy.done = nowDone;
            copy.total = nowTotal;
            return copy;
        }
    }

    public sealed class Frame
    {
        public string type = "unity";
        public Snapshot unity;
    }

    public sealed class Command
    {
        public string op, type, action, id, kind, value;
        public string cmd;
        public float speed;
        // A scan
        public string step, scope, mode, tolerance, @object, @class, field;
        public int limit;
    }

    internal sealed class Bridge
    {
        // A game restarted by Steam loses the variable. The file still has it.
        private static readonly string PathToken = ReadToken();
        public static bool Enabled => PathToken != null;
        private static readonly CultureInfo Inv = CultureInfo.InvariantCulture;
        private const int MaxFields = 4096, Recorded = 200000, MostRecorded = 500000, Shown = 500;
        // How far a scan follows references, and how much it reads of one list.
        private const int MaxDepth = 8, MaxElements = 10000;
        private readonly CancellationTokenSource stop = new CancellationTokenSource();
        private readonly ConcurrentQueue<Command> commands = new ConcurrentQueue<Command>();
        private readonly HashSet<string> keys = new HashSet<string>();
        private readonly Dictionary<string, Lock> locks = new Dictionary<string, Lock>();
        private readonly Dictionary<string, Track> tracks = new Dictionary<string, Track>();
        private Dictionary<string, Slot> slots = new Dictionary<string, Slot>();
        // The candidates of a search, and those of them which the trainer shows.
        private Paged<Candidate> found = new Paged<Candidate>();
        private List<Slot> shown = new List<Slot>();
        private Report report;
        private Tuple<Paged<Candidate>, List<Slot>, Report> undo;
        // Another one for every connection. Candidates do not outlive it.
        private string run;
        private int done, total;
        private IEnumerator<bool> scan, search, bind;
        // Starts a first scan over.
        private Func<IEnumerator<bool>> again;
        private Frame latest;
        private float quietUntil, nextSnapshot, nextPrefs, nextWindow, nextRefresh, nextBind, bindDelay = FirstBind;
        private int scene;
        private float? originalScale, appliedScale;
        private float? speed;
        private string message = "", view = "", filter = "";
        private bool scanned, stopped, borderless, stale = true, scenes = true;
        private volatile bool connected;

        public Bridge() { NewScan(); Task.Run(Exchange); }

        private static string ReadToken()
        {
            try
            {
                var token = Environment.GetEnvironmentVariable("UNIVERSALCHEATS_SESSION");
                var file = Path.ChangeExtension(Assembly.GetExecutingAssembly().Location, ".session");
                if (string.IsNullOrEmpty(token) && File.Exists(file)) token = File.ReadAllText(file);
                return token != null && System.Text.RegularExpressions.Regex.IsMatch(token, @"^/[0-9a-f]{48}\z") ? token : null;
            }
            catch (Exception) { return null; }
        }

        // The game may start before the trainer listens, or outlive a connection.
        private async Task Exchange()
        {
            string failure = null;
            while (!stop.IsCancellationRequested)
            {
                try
                {
                    using (var socket = new ClientWebSocket())
                        await Talk(socket, stop.Token);
                }
                catch (Exception e)
                {
                    if (!stop.IsCancellationRequested && failure != e.Message)
                        Console.WriteLine("UniversalCheats: " + (failure = e.Message) + " Retrying.");
                }
                connected = false;
                try { await Task.Delay(1000, stop.Token); } catch (Exception) { return; }
            }
        }

        private async Task Talk(ClientWebSocket socket, CancellationToken token)
        {
            await socket.ConnectAsync(new Uri("ws://127.0.0.1:18492" + PathToken), token);
            Interlocked.Exchange(ref latest, null);
            connected = true;
            var receive = Receive(socket, token);
            var writer = new DataContractJsonSerializer(typeof(Frame));
            while (!receive.IsCompleted)
            {
                var frame = Interlocked.Exchange(ref latest, null);
                if (frame != null)
                {
                    using (var bytes = new MemoryStream())
                    {
                        writer.WriteObject(bytes, frame);
                        await socket.SendAsync(new ArraySegment<byte>(bytes.ToArray()), WebSocketMessageType.Text, true, token);
                    }
                }
                await Task.Delay(30, token);
            }
            await receive;
        }

        private async Task Receive(ClientWebSocket socket, CancellationToken token)
        {
            var reader = new DataContractJsonSerializer(typeof(Command));
            var buffer = new byte[65536];
            while (true)
            {
                int used = 0;
                WebSocketReceiveResult result;
                do
                {
                    if (used == buffer.Length) return;
                    result = await socket.ReceiveAsync(new ArraySegment<byte>(buffer, used, buffer.Length - used), token);
                    if (result.MessageType != WebSocketMessageType.Text) return;
                    used += result.Count;
                } while (!result.EndOfMessage);
                // The trainer sends every pinned and locked value at once.
                if (commands.Count >= 2048) return;
                using (var bytes = new MemoryStream(buffer, 0, used))
                    commands.Enqueue((Command)reader.ReadObject(bytes));
            }
        }

        public void Stop()
        {
            if (stopped) return;
            stopped = true;
            stop.Cancel();
            try { if (borderless) RememberExclusive(); } catch (Exception) { }
            Release();
        }

        // Undo the time scale and drop everything that belongs to a connection.
        private void Release()
        {
            if (wasInBackground.HasValue) try { RunInBackground(wasInBackground.Value); } catch (Exception) { }
            wasInBackground = null;
            if (speed.HasValue) Time.timeScale = 1f;
            else if (originalScale.HasValue && Time.timeScale == appliedScale) Time.timeScale = originalScale.Value;
            speed = null;
            originalScale = null;
            while (commands.TryDequeue(out _)) { }
            slots.Clear();
            locks.Clear();
            tracks.Clear();
            run = null;
            NewScan();
            scan = bind = null;
            BindSoon();
            scanned = false;
            view = filter = message = "";
            stale = true;
        }

        // Work in small slices so a large scene does not stall the game.
        private static bool Finished(IEnumerator<bool> work, System.Diagnostics.Stopwatch clock, int milliseconds = 3)
        {
            do { if (!work.MoveNext()) return true; } while (clock.ElapsedMilliseconds < milliseconds);
            return false;
        }

        // Kept apart: a stripped Unity method fails when its caller is compiled.
        private static int SceneKey() => SceneManager.GetActiveScene().GetHashCode() * 31 + SceneManager.sceneCount;

        // Leave a new scene alone while its objects are still being set up.
        private bool Settling(float now)
        {
            if (scenes)
            {
                try
                {
                    int key = SceneKey();
                    if (key != scene)
                    {
                        scene = key;
                        quietUntil = now + 2.5f;
                        scan = bind = null;
                        // The new scene has other objects.
                        if (search != null && again != null) search = again();
                        stale = true;
                        BindSoon();
                    }
                }
                catch (Exception) { scenes = false; }
            }
            return now < quietUntil;
        }

        // Kept apart, as Unity versions before 2018.1 lack these.
        private static bool IsExclusive() => Screen.fullScreenMode == FullScreenMode.ExclusiveFullScreen;
        private static void SetBorderless() => Screen.fullScreenMode = FullScreenMode.FullScreenWindow;

        // Where Unity saves the mode for the next start. The game is closing,
        // so changing the mode itself has no effect any more.
        private static void RememberExclusive()
        {
            PlayerPrefs.SetInt("Screenmanager Fullscreen mode", (int)FullScreenMode.ExclusiveFullScreen);
            PlayerPrefs.Save();
        }

        // In exclusive full screen the game minimizes itself when the overlay
        // takes the focus. Games choose the mode in their own settings, so the
        // command line alone cannot prevent that.
        private void KeepVisible(float now)
        {
            if (now < nextWindow) return;
            nextWindow = now + 1;
            try
            {
                if (!IsExclusive()) return;
                SetBorderless();
                borderless = true;
            }
            catch (Exception) { nextWindow = float.PositiveInfinity; }
        }

        // Most games pause without the focus, which the overlay has on Windows.
        // Values would neither change nor arrive until it closes.
        private bool? wasInBackground;
        private bool background = true;

        // Kept apart, as a game may lack these.
        private static bool InBackground() => Application.runInBackground;
        private static void RunInBackground(bool run) => Application.runInBackground = run;

        private void KeepRunning()
        {
            if (!background) return;
            try
            {
                if (InBackground()) return;
                Console.WriteLine("UniversalCheats: the game now runs without the focus.");
                wasInBackground = false;
                RunInBackground(true);
            }
            catch (Exception e) { background = false; Console.WriteLine("UniversalCheats: the game pauses under the overlay: " + e.Message); }
        }

        public void Tick()
        {
            KeepVisible(Time.realtimeSinceStartup);
            if (!connected) { if (scanned) Release(); return; }
            KeepRunning();
            var now = Time.realtimeSinceStartup;
            if (!scanned) { scanned = true; DiscoverKeys(); }
            var clock = System.Diagnostics.Stopwatch.StartNew();
            Holder.Forget();
            while (commands.TryDequeue(out var cmd))
            {
                try {
                    if (cmd.op != null) { SetLock(cmd); continue; }
                    if (cmd.action == "view") { view = cmd.id; stale = true; }
                    else if (cmd.action == "track") SetTrack(cmd);
                    else if (cmd.action == "untrack") tracks.Remove(cmd.id);
                    else { message = ""; if (cmd.cmd == "scan") Scan(cmd); else Apply(cmd); }
                }
                catch (Exception e) { message = e.Message; }
                nextSnapshot = 0;
            }
            if (Settling(now)) { /* Watched and locked values continue below. */ }
            else if (search != null)
            {
                try { if (Finished(search, clock, 6)) { search = null; nextSnapshot = 0; } }
                catch (Exception e) { search = null; message = "Search: " + e.Message; }
            }
            else if (scan != null || stale && (view == "" || view == "field"))
            {
                // Objects are listed on request and after a scene change, never on a timer.
                stale = false;
                try {
                    scan = scan ?? ScanFields();
                    if (Finished(scan, clock)) scan = null;
                } catch (Exception e) { scan = null; message = "Scan: " + e.Message; }
            }
            else if (bind != null || now >= nextBind)
            {
                try {
                    if (bind == null && !AnyMissing()) { nextBind = now + 1; bindDelay = FirstBind; }
                    else if (Finished(bind = bind ?? Bind(), clock))
                    {
                        bind = null;
                        nextBind = now + bindDelay;
                        // Listing all objects can take a few milliseconds.
                        bindDelay = Math.Min(bindDelay * 2, 60);
                        nextSnapshot = 0;
                    }
                } catch (Exception e) { bind = null; nextBind = now + 60; message = "Quick list: " + e.Message; }
            }
            Refresh(now);
            Hold(now);
            if (speed.HasValue && Time.timeScale != speed.Value) Time.timeScale = speed.Value;
            if (now >= nextSnapshot)
            {
                nextSnapshot = now + 0.35f;
                Interlocked.Exchange(ref latest, new Frame { unity = new Snapshot {
                    scale = Time.timeScale, rows = Rows(), message = message,
                    matches = found.Count, searching = search != null, can_back = undo != null, scan = report.With(done, total) } });
            }
            // Objects must not be kept alive between frames.
            Holder.Forget();
        }

        private Row[] Rows()
        {
            var rows = new List<Row>();
            var sent = new HashSet<string>();
            void Pref(string group, string id, string key)
            {
                if (!sent.Add(group + "\n" + id)) return;
                try {
                    if (!ReadPref(key, out var value)) return;
                    keys.Add(key);
                    rows.Add(MakeRow(id, group, "", key, value));
                } catch (Exception e) { message = "PlayerPrefs: " + e.Message; }
            }
            // A result stays in its list when the object is gone.
            void Field(string group, string id, Slot slot, bool result = false)
            {
                bool match = group == "match", gone = !slot.Read(out var value);
                if (gone && !result || !sent.Add(group + "\n" + id)) return;
                rows.Add(new Row { id = id, group = group, owner = slot.Root.Owner, className = slot.Root.Layout.Name, instance = slot.Root.Instance,
                    name = slot.Name, kind = slot.Kind, value = gone ? "" : slot.Member.Show(value), gone = gone,
                    previous = match ? slot.Member.Show(slot.Last) : null });
            }
            // Pinned and locked values are sent whichever tab is open.
            foreach (var track in tracks.Values)
                if (track.Pref != null) Pref("path", track.Path, track.Pref);
                else if (track.Slot != null) Field("path", track.Path, track.Slot);
            foreach (var held in locks.Values)
                if (held.Action == "pref") Pref("pref", held.Id, held.Id);
                else if (held.Slot != null) Field(held.Action, held.Id, held.Slot);
            if (view == "" || view == "pref") foreach (string key in new List<string>(keys)) Pref("pref", key, key);
            if (view == "" || view == "field") foreach (var slot in slots.Values) Field("field", slot.Id, slot);
            if (view == "" || view == "match") foreach (var slot in shown) Field("match", slot.Id, slot, true);
            return rows.ToArray();
        }

        // A pinned value. Object IDs change with every start and scene, so it is
        // found by names: [Object/]Class.field or PlayerPrefs/key. " [2]" at the
        // end means the second object which fits.
        private sealed class Track
        {
            public readonly string Path, Pref;
            private readonly string owner, rest;
            public readonly int Index = 1;
            public Slot Slot;
            public int Left;

            public Track(string path)
            {
                Path = path;
                const string prefs = "PlayerPrefs/";
                if (path.StartsWith(prefs, StringComparison.Ordinal)) { Pref = path.Substring(prefs.Length); return; }
                var parts = System.Text.RegularExpressions.Regex.Match(path, @"^(?:(.*)/)?([^/.][^/]*\.[^/]*?[^/.])(?: \[([0-9]{1,4})\])?\z",
                    System.Text.RegularExpressions.RegexOptions.Singleline);
                if (!parts.Success) throw new ArgumentException("Enter a path such as PlayerStats.hp");
                if (parts.Groups[1].Success) owner = parts.Groups[1].Value;
                rest = parts.Groups[2].Value;
                if (parts.Groups[3].Success) Index = int.Parse(parts.Groups[3].Value, Inv);
            }

            public bool Missing => Pref == null && (Slot == null || !Slot.Alive);

            private static bool Same(string a, string b) => string.Equals(a, b, StringComparison.OrdinalIgnoreCase);

            // The namespace may be left out.
            private static bool IsType(string full, string type) => Same(full, type) || full.EndsWith("." + type, StringComparison.OrdinalIgnoreCase)
                || full.EndsWith("+" + type, StringComparison.OrdinalIgnoreCase);

            // Both the class and the name can contain dots.
            public Slot Find(Root root)
            {
                if (owner != null && !Same(owner, root.Owner)) return null;
                int end = rest.IndexOf('[');
                Holder holder = null;
                for (int dot = rest.IndexOf('.'); dot > 0 && (end < 0 || dot < end); dot = rest.IndexOf('.', dot + 1))
                {
                    string type = rest.Substring(0, dot);
                    bool own = IsType(root.Layout.Name, type);
                    if (!own && !root.Layout.Declares(name => IsType(name, type))) continue;
                    var slot = Slot.Find(holder = holder ?? new Holder(root), rest.Substring(dot + 1), out var first);
                    if (slot != null && (own || IsType(first, type))) return slot;
                }
                return null;
            }
        }

        private const float FirstBind = 5;
        private void BindSoon() { nextBind = 0; bindDelay = FirstBind; }

        private void SetTrack(Command cmd)
        {
            var track = tracks[cmd.id] = new Track(cmd.id);
            // Pinned from a list: this very object, until it is gone.
            if (track.Pref == null && !string.IsNullOrEmpty(cmd.value))
                try { track.Slot = FindSlot(cmd.kind, cmd.value); } catch (ArgumentException) { }
            if (track.Missing) BindSoon();
        }

        // Follows a pinned value when the game replaces an object on the way to it,
        // such as after loading a save.
        private void Refresh(float now)
        {
            if (now < nextRefresh) return;
            nextRefresh = now + 0.25f;
            foreach (var track in tracks.Values)
                if (track.Slot != null && track.Missing) track.Slot = track.Find(track.Slot.Root) ?? track.Slot;
        }

        private bool AnyMissing()
        {
            foreach (var track in tracks.Values) if (track.Missing) return true;
            return false;
        }

        private IEnumerator<bool> Bind()
        {
            var open = new List<Track>();
            foreach (var track in tracks.Values)
                if (track.Missing) { track.Slot = null; track.Left = track.Index; open.Add(track); }
            foreach (var root in Roots((owner, type, engine) => true))
            {
                yield return true;
                if (root == null) continue;
                foreach (var track in open)
                {
                    if (track.Left == 0) continue;
                    var slot = track.Find(root);
                    if (slot != null && --track.Left == 0) track.Slot = slot;
                }
            }
        }

        // The preference an edit refers to, or null.
        private string PrefKey(string action, string id) => action == "pref" ? id
            : action == "path" && tracks.TryGetValue(id, out var track) ? track.Pref : null;

        private Slot FindSlot(string group, string id)
        {
            Slot slot = null;
            if (group == "path") slot = tracks.TryGetValue(id, out var track) ? track.Slot : null;
            else if (group == "field") slots.TryGetValue(id, out slot);
            else if (group == "match") slot = shown.Find(item => item.Id == id);
            if (slot == null && locks.TryGetValue(group + "\n" + id, out var held)) slot = held.Slot;
            if (slot == null || !slot.Alive) throw new ArgumentException("This value disappeared. Scan again.");
            return slot;
        }

        private sealed class Lock
        {
            public string Action, Id, Kind, Text;
            /// Of a preference or the time scale.
            public object Value;
            public Slot Slot;
            // What the text means for the value it was last used for.
            private Member known;
            private Sample sample;

            public Sample For(Slot slot)
            {
                if (known != slot.Member) { sample = slot.Member.Parse(Text); known = slot.Member; }
                return sample;
            }
        }

        private void SetLock(Command cmd)
        {
            string key = cmd.action + "\n" + cmd.id;
            if (cmd.op != "lock") { locks.Remove(key); return; }
            // The names of an enum are known once its value is found.
            var value = cmd.kind == "Enum" ? null : Parse(cmd.kind, cmd.value);
            if (cmd.action == "scale") CheckScale((float)value);
            var made = new Lock { Action = cmd.action, Id = cmd.id, Kind = cmd.kind, Text = cmd.value, Value = value };
            // A saved lock can come before its value exists.
            if (cmd.action == "path" && !tracks.ContainsKey(cmd.id)) SetTrack(new Command { id = cmd.id });
            if (cmd.action == "field" || cmd.action == "match")
            {
                // Keep the slot so the lock outlives another scan.
                made.Slot = locks.TryGetValue(key, out var held) && held.Slot != null && held.Slot.Alive
                    ? held.Slot : FindSlot(cmd.action, cmd.id);
                if (made.Slot.Kind != cmd.kind) throw new ArgumentException("Value changed type");
                made.For(made.Slot);
            }
            locks[key] = made;
        }

        private void Hold(float now)
        {
            if (locks.Count == 0) return;
            // Preference reads cross into native code, so check them less often.
            bool prefs = now >= nextPrefs;
            if (prefs) nextPrefs = now + 0.1f;
            foreach (var item in locks.Values)
            {
                try {
                    if (item.Action == "scale") {
                        if (!Time.timeScale.Equals(item.Value)) SetScale((float)item.Value);
                        continue;
                    }
                    string pref = PrefKey(item.Action, item.Id);
                    if (pref != null) {
                        // Unity writes preferences to disk itself on exit.
                        if (prefs && keys.Contains(pref)
                            && ReadPref(pref, out var current) && current.GetType() == item.Value?.GetType()
                            && !current.Equals(item.Value)) WritePref(pref, item.Value);
                        continue;
                    }
                    var slot = item.Slot;
                    if (item.Action == "path" && tracks.TryGetValue(item.Id, out var track)) slot = track.Slot;
                    if (slot != null && slot.Kind == item.Kind && slot.Read(out var now_) && !now_.Same(item.For(slot))) slot.Write(item.For(slot));
                } catch (Exception e) { message = "Lock: " + e.Message; }
            }
        }

        private static void CheckScale(float scale)
        {
            if (scale < 0 || scale > 10) throw new ArgumentException("Expected 0–10");
        }

        private void SetScale(float scale)
        {
            originalScale = originalScale ?? Time.timeScale;
            Time.timeScale = scale;
            appliedScale = scale;
        }

        private static void WritePref(string key, object value)
        {
            if (value is int i) PlayerPrefs.SetInt(key, i);
            else if (value is float f) PlayerPrefs.SetFloat(key, f);
            else PlayerPrefs.SetString(key, (string)value);
        }

        private static Row MakeRow(string id, string group, string owner, string name, object value)
        {
            return new Row { id = id, group = group, owner = owner, name = name, kind = value is int ? "Int" : value is float ? "Float" : "String",
                value = value is float f ? f.ToString("R", Inv) : Convert.ToString(value, Inv) };
        }

        private static object Parse(string kind, string text)
        {
            const NumberStyles whole = NumberStyles.Integer;
            switch (kind)
            {
                case "Int": return int.Parse(text, whole, Inv);
                case "Long": return long.Parse(text, whole, Inv);
                case "Short": return short.Parse(text, whole, Inv);
                case "SByte": return sbyte.Parse(text, whole, Inv);
                case "UInt": return uint.Parse(text, whole, Inv);
                case "UShort": return ushort.Parse(text, whole, Inv);
                case "Byte": return byte.Parse(text, whole, Inv);
                case "Float":
                    float f = float.Parse(text, NumberStyles.Float, Inv);
                    if (!float.IsInfinity(f) && !float.IsNaN(f)) return f;
                    break;
                case "Double":
                    double d = double.Parse(text, NumberStyles.Float, Inv);
                    if (!double.IsInfinity(d) && !double.IsNaN(d)) return d;
                    break;
                case "Bool": return bool.Parse(text);
                case "String": return text;
            }
            throw new ArgumentException("Invalid value");
        }

        private void Apply(Command cmd)
        {
            if (cmd.cmd == "set_speed" && cmd.speed >= 0.25f && cmd.speed <= 10f) {
                Time.timeScale = cmd.speed;
                originalScale = null;
                speed = cmd.speed == 1f ? (float?)null : cmd.speed;
                return;
            }
            if (cmd.type != "unity") return;
            if (cmd.action == "scan") { DiscoverKeys(); scan = null; stale = true; return; }
            if (cmd.action == "class") { filter = cmd.id.Trim(); scan = null; stale = true; return; }
            if (cmd.action == "scale") {
                float scale = (float)Parse("Float", cmd.value);
                CheckScale(scale);
                speed = null;
                SetScale(scale);
                return;
            }
            if (cmd.action == "lookup") {
                if (!ReadPref(cmd.id, out _)) throw new ArgumentException("PlayerPrefs key not found");
                keys.Add(cmd.id);
                return;
            }
            string pref = PrefKey(cmd.action, cmd.id);
            if (pref == null && (cmd.action == "field" || cmd.action == "match" || cmd.action == "path")) {
                var slot = FindSlot(cmd.action, cmd.id);
                if (slot.Kind == cmd.kind) { slot.Write(slot.Member.Parse(cmd.value)); return; }
            }
            object value = Parse(cmd.kind, cmd.value);
            if (pref != null && keys.Contains(pref)
                && ReadPref(pref, out var current) && current.GetType() == value.GetType()) {
                WritePref(pref, value);
                PlayerPrefs.Save();
                return;
            }
            throw new ArgumentException("Value disappeared or changed type. Refresh the inspector.");
        }

        // Unity has no public key iterator. Read names only from this game's
        // platform store and verify them through PlayerPrefs before exposing them.
        private void DiscoverKeys()
        {
            try
            {
#if NET6_0_OR_GREATER
                if (OperatingSystem.IsWindows())
#else
                if (Path.DirectorySeparatorChar == '\\')
#endif
                {
                    using (var key = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(
                        @"Software\" + Application.companyName + "\\" + Application.productName))
                    {
                        if (key == null) return;
                        foreach (var name in key.GetValueNames())
                        {
                            var plain = System.Text.RegularExpressions.Regex.Replace(name, "_h[0-9]+$", "");
                            if (ReadPref(plain, out _)) keys.Add(plain);
                            else if (ReadPref(name, out _)) keys.Add(name);
                        }
                    }
                }
                else
                {
                    string path = Path.Combine(Application.persistentDataPath, "prefs");
                    if (!File.Exists(path)) return;
                    using (var xml = XmlReader.Create(path, new XmlReaderSettings { DtdProcessing = DtdProcessing.Prohibit, XmlResolver = null }))
                        while (xml.Read())
                            if (xml.NodeType == XmlNodeType.Element && xml.Name == "pref"
                                && xml.GetAttribute("name") is string name) keys.Add(name);
                }
            }
            catch (Exception e) { message = "Enter a known PlayerPrefs key. " + e.Message; }
        }

        // A key exists with a type if two defaults give the same result. HasKey
        // is not used: IL2CPP games which do not call it lack a working one.
        private static readonly Func<string, object>[] Readers = {
            key => PlayerPrefs.GetInt(key, 0) == PlayerPrefs.GetInt(key, 1) ? (object)PlayerPrefs.GetInt(key, 0) : null,
            key => PlayerPrefs.GetFloat(key, 0) == PlayerPrefs.GetFloat(key, 1) ? (object)PlayerPrefs.GetFloat(key, 0) : null,
            key => PlayerPrefs.GetString(key, "") == PlayerPrefs.GetString(key, "?") ? PlayerPrefs.GetString(key, "") : null,
        };

        private static bool ReadPref(string key, out object value)
        {
            value = null;
            for (int i = 0; i < Readers.Length && value == null; i++)
            {
                if (Readers[i] == null) continue;
                try { value = Readers[i](key); }
                catch (Exception) { Readers[i] = null; /* Stripped from this game. */ }
            }
            return value != null;
        }

        // --- Searching ---

        private struct Candidate
        {
            public Holder Holder;
            public Member Member;
            public int Index;
            /// At the last scan.
            public Sample Value;
            /// Others belong to an object of which another value matched.
            public bool Hit;
        }

        private void NewScan()
        {
            search = null;
            again = null;
            undo = null;
            found = new Paged<Candidate>();
            shown = new List<Slot>();
            done = total = 0;
            run = run ?? Guid.NewGuid().ToString("N").Substring(0, 12);
#if NET6_0
            report = new Report { engine = "Unity IL2CPP", run = run };
#else
            report = new Report { engine = "Unity Mono", run = run };
#endif
        }

        private void Scan(Command cmd)
        {
            if (cmd.step == "back")
            {
                if (search == null && undo != null)
                {
                    found = undo.Item1;
                    shown = undo.Item2;
                    report = undo.Item3;
                    undo = null;
                    done = total = 0;
                }
                return;
            }
            if (cmd.step == "new") { NewScan(); return; }
            // A first scan that did not end is nothing to go on with.
            if (cmd.step == "stop") { if (report.generation == 0) NewScan(); search = null; return; }
            var goal = new ScanGoal(cmd);
            var names = new ScanNames(cmd);
            if (cmd.step == "next")
            {
                if (search != null) throw new ArgumentException("The previous scan is still running.");
                if (report.generation == 0) throw new ArgumentException("Start with First Scan.");
                again = null;
                search = Next(cmd, goal, names);
                return;
            }
            NewScan();
            again = () => First(cmd, goal, names);
            search = again();
        }

        // Looks through active components, static fields and what they refer to, one
        // component after the other.
        private IEnumerator<bool> First(Command cmd, ScanGoal goal, ScanNames names)
        {
            var kept = new Paged<Candidate>();
            var seen = new Seen();
            var open = new Queue<Holder>();
            bool whole = cmd.scope == "object", cut = false;
            int objects = 0, limit = cmd.limit > 0 ? Math.Min(cmd.limit, MostRecorded) : Recorded;
            bool Wanted(Member member) => (!member.Engine || !names.Any)
                && (goal.Covers(member.Kind) || whole && member.Kind != Kind.String);
            foreach (var root in Roots((owner, type, engine) => (!engine || !names.Any) && names.Object(owner, type)))
            {
                yield return true;
                if (root == null) continue;
                int before = kept.Count;
                bool any = false;
                open.Clear();
                open.Enqueue(new Holder(root));
                while (open.Count > 0 && kept.Count < limit)
                {
                    var holder = open.Dequeue();
                    // A part of a long list at a time.
                    for (int i = 0; Visit(holder, i, i + 32); i += 32) yield return true;
                    yield return true;
                }
                cut |= kept.Count >= limit;
                // Nothing in it matched, so it is no candidate.
                if (!any) kept.Truncate(before);
                else objects++;
                if (kept.Count >= limit) break;

                // False at the end of the list.
                bool Visit(Holder holder, int from, int to)
                {
                    try
                    {
                        var target = holder.Object();
                        if (target == default(Ref)) return false;
                        int count = Math.Min(holder.Layout.Count(target), MaxElements);
                        for (int i = from; i < to && i < count; i++)
                        {
                            var at = holder.Layout.At(target, i);
                            if (at == default(Ref)) continue;
                            foreach (var member in holder.Layout.Values)
                            {
                                if (kept.Count >= limit) return false;
                                if (!Wanted(member) || !member.Read(at, out var value)) continue;
                                int index = i;
                                bool hit = goal.Keeps(member.Kind, value, null, member.NameOf)
                                    && (names.AnyField || names.Field(() => holder.NameOf(index, member)));
                                any |= hit;
                                if (hit || whole) kept.Add(new Candidate { Holder = holder, Member = member, Index = i, Value = value, Hit = hit });
                            }
                            if (holder.Depth >= MaxDepth || at == default(Ref)) continue;
                            foreach (var link in holder.Layout.Links)
                                if (holder.Follow(link, i, at, seen) is Holder inner) open.Enqueue(inner);
                        }
                        return to < count;
                    }
                    catch (Exception) { return false; /* Destroyed or unusual. */ }
                }
            }
            Finish(cmd, kept, objects, 0, cut);
        }

        // Reads the candidates again and nothing else.
        private IEnumerator<bool> Next(Command cmd, ScanGoal goal, ScanNames names)
        {
            var old = found;
            var kept = new Paged<Candidate>();
            bool whole = cmd.scope == "object", any = false, named = false;
            int objects = 0, lost = 0, before = 0;
            Root root = null;
            total = old.Count;
            for (done = 0; done < old.Count; done++)
            {
                var item = old[done];
                if (item.Holder.Root != root)
                {
                    // The values of an object are next to each other.
                    if (!any) kept.Truncate(before);
                    else objects++;
                    root = item.Holder.Root;
                    before = kept.Count;
                    any = false;
                    named = names.Object(root.Owner, root.Layout.Name);
                }
                if (Slot.Read(item.Holder, item.Member, item.Index, out var value))
                {
                    item.Hit = named && goal.Keeps(item.Member.Kind, value, item.Value, item.Member.NameOf)
                        && (names.AnyField || names.Field(() => item.Holder.NameOf(item.Index, item.Member)));
                    item.Value = value;
                    any |= item.Hit;
                    if (item.Hit || whole) kept.Add(item);
                }
                else lost++;
                yield return true;
            }
            if (!any) kept.Truncate(before);
            else objects++;
            Finish(cmd, kept, objects, lost, false);
        }

        private void Finish(Command cmd, Paged<Candidate> kept, int objects, int lost, bool cut)
        {
            if (cmd.step == "next") undo = Tuple.Create(found, shown, report);
            found = kept;
            shown = new List<Slot>();
            for (int i = 0; i < kept.Count && shown.Count < Shown; i++)
                if (kept[i].Hit) shown.Add(new Slot(kept[i].Holder, kept[i].Member, kept[i].Index) { Last = kept[i].Value });
            report = new Report { engine = report.engine, run = report.run, generation = report.generation + 1, objects = objects, lost = lost, cut = cut,
                scope = cmd.scope, mode = cmd.mode, time = DateTimeOffset.UtcNow.ToUnixTimeSeconds() };
        }

        // --- Listing ---

        private IEnumerator<bool> ScanFields()
        {
            var next = new Dictionary<string, Slot>();
            bool Fits(string name) => name.IndexOf(filter, StringComparison.OrdinalIgnoreCase) >= 0;
            foreach (var root in Roots((owner, type, engine) => filter == "" ? !engine : Fits(owner) || Fits(type)))
            {
                yield return true;
                if (root == null) continue;
                var holder = new Holder(root);
                foreach (var member in root.Layout.Values)
                {
                    if (filter == "" && (member.Engine || member.Vector)) continue;
                    if (next.Count >= MaxFields)
                    {
                        message = "Showing the first " + MaxFields + " fields. Find a class or object by name.";
                        slots = next;
                        yield break;
                    }
                    var slot = new Slot(holder, member, 0);
                    next[slot.Id] = slot;
                    yield return true;
                }
            }
            slots = next;
        }

        // Yields null between objects so the caller can stop for this frame. "wanted"
        // is asked with the names of the object and its class, and whether the class is
        // part of the engine.
        private IEnumerable<Root> Roots(Func<string, string, bool, bool> wanted)
        {
#if NET6_0
            var objects = UnityEngine.Object.FindObjectsOfType(Il2CppType.Of<MonoBehaviour>());
#else
            var objects = UnityEngine.Object.FindObjectsOfType<MonoBehaviour>();
#endif
            total = objects.Length;
            for (int i = 0; i < objects.Length; i++)
            {
                yield return null;
                done = i;
                Root root = null;
                try
                {
                    // Objects may have been destroyed since the last frame.
#if NET6_0
                    var found = objects[i];
                    if (found is null || found.Pointer == IntPtr.Zero || !found) continue;
                    var target = found.TryCast<MonoBehaviour>();
#else
                    var target = objects[i];
#endif
                    if (!Root.IsAlive(target) || !target.isActiveAndEnabled) continue;
                    var layout = Layout.Of(target);
                    if (layout.Empty || layout.Name.StartsWith("UniversalCheats.", StringComparison.Ordinal)) continue;
                    string owner = target.gameObject.name;
                    if (!wanted(owner, layout.Name, Layout.IsEngine(layout.Name))) continue;
                    root = new Root(target, layout, owner, target.GetInstanceID());
                }
                catch (Exception) { continue; /* Destroyed object. */ }
                yield return root;
            }
            foreach (var layout in Layout.OfStatics())
                yield return layout != null && wanted("static", layout.Name, false) ? new Root(layout) : null;
            done = total;
        }
    }
}
