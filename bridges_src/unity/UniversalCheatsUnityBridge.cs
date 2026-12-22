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
#if NET6_0
using BepInEx.Unity.IL2CPP;
using Il2CppInterop.Runtime;
#endif

namespace UniversalCheats
{
    [BepInPlugin("io.github.gakomi.universalcheats", "UniversalCheats", "0.2.0")]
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
#endif
        private Bridge bridge;
        public void Awake() => Guard(() => { if (Bridge.Enabled) bridge = new Bridge(); });
        public void Update() => Guard(() => bridge?.Tick());
        public void OnDestroy() => Guard(() => bridge?.Stop());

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
        public string id, group, owner, name, kind, value;
        public string className = "";
        public int instance;
    }

    public sealed class Snapshot
    {
        public float scale;
        public Row[] rows;
        public string message;
        public int matches;
        public bool searching;
    }

    public sealed class Frame
    {
        public string type = "unity";
        public Snapshot unity;
    }

    public sealed class Command
    {
        public string op, type, action, id, kind, value;
    }

    internal sealed class Bridge
    {
        // A game restarted by Steam loses the variable. The file still has it.
        private static readonly string PathToken = ReadToken();
        public static bool Enabled => PathToken != null;
        private static readonly CultureInfo Inv = CultureInfo.InvariantCulture;
        private const int MaxFields = 4096, MaxFound = 50000, Shown = 500;
        private readonly CancellationTokenSource stop = new CancellationTokenSource();
        private readonly ConcurrentQueue<Command> commands = new ConcurrentQueue<Command>();
        private readonly HashSet<string> keys = new HashSet<string>();
        private readonly Dictionary<string, Lock> locks = new Dictionary<string, Lock>();
        private readonly Dictionary<string, Pin> pins = new Dictionary<string, Pin>();
        private Dictionary<string, Slot> slots = new Dictionary<string, Slot>();
        private List<Slot> found = new List<Slot>();
        private IEnumerator<bool> scan, search;
        private Frame latest;
        private float nextScan, nextSnapshot, nextPrefs;
        private float? originalScale, appliedScale;
        private string message = "", view = "", filter = "";
        private bool scanned, stopped;
        private volatile bool connected;

        public Bridge() { Task.Run(Exchange); }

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
                if (commands.Count >= 128) return;
                using (var bytes = new MemoryStream(buffer, 0, used))
                    commands.Enqueue((Command)reader.ReadObject(bytes));
            }
        }

        public void Stop()
        {
            if (stopped) return;
            stopped = true;
            stop.Cancel();
            Release();
        }

        // Undo the time scale and drop everything that belongs to a connection.
        private void Release()
        {
            if (originalScale.HasValue && Time.timeScale == appliedScale) Time.timeScale = originalScale.Value;
            originalScale = null;
            while (commands.TryDequeue(out _)) { }
            slots.Clear();
            locks.Clear();
            pins.Clear();
            found.Clear();
            scan = search = null;
            scanned = false;
            view = filter = message = "";
            nextScan = 0;
        }

        // Work in small slices so a large scene does not stall the game.
        private static bool Finished(IEnumerator<bool> work, System.Diagnostics.Stopwatch clock)
        {
            do { if (!work.MoveNext()) return true; } while (clock.ElapsedMilliseconds < 3);
            return false;
        }

        public void Tick()
        {
            if (!connected) { if (scanned) Release(); return; }
            var now = Time.realtimeSinceStartup;
            if (!scanned) { scanned = true; DiscoverKeys(); }
            var clock = System.Diagnostics.Stopwatch.StartNew();
            while (commands.TryDequeue(out var cmd))
            {
                try {
                    if (cmd.op != null) { SetLock(cmd); continue; }
                    if (cmd.action == "view") { view = cmd.id; nextScan = 0; }
                    else if (cmd.action == "pin") SetPin(cmd);
                    else { message = ""; Apply(cmd); }
                }
                catch (Exception e) { message = e.Message; }
                nextSnapshot = 0;
            }
            if (search != null)
            {
                try { if (Finished(search, clock)) { search = null; nextSnapshot = 0; } }
                catch (Exception e) { search = null; message = "Search: " + e.Message; }
            }
            else if (scan != null || now >= nextScan && (view == "" || view == "field"))
            {
                try {
                    scan = scan ?? ScanFields();
                    if (Finished(scan, clock)) { scan = null; nextScan = now + 3; }
                } catch (Exception e) { scan = null; nextScan = now + 3; message = "Scan: " + e.Message; }
            }
            Hold(now);
            if (now < nextSnapshot) return;
            nextSnapshot = now + 0.35f;
            Interlocked.Exchange(ref latest, new Frame { unity = new Snapshot {
                scale = Time.timeScale, rows = Rows(), message = message,
                matches = found.Count, searching = search != null } });
        }

        private Row[] Rows()
        {
            var rows = new List<Row>();
            var sent = new HashSet<string>();
            void Pref(string key)
            {
                if (!sent.Add("pref\n" + key)) return;
                try {
                    if (ReadPref(key, out var value))
                        rows.Add(MakeRow(key, "pref", "", key, value));
                } catch (Exception e) { message = "PlayerPrefs: " + e.Message; }
            }
            void Field(string group, Slot slot)
            {
                if (!slot.Target || !sent.Add(group + "\n" + slot.Id)) return;
                try {
                    var value = slot.Read();
                    if (value == null) return;
                    var row = MakeRow(slot.Id, group, slot.Owner, slot.Member.Name, value);
                    row.className = slot.ClassName;
                    row.instance = slot.Instance;
                    rows.Add(row);
                } catch (Exception) { /* Scene unloaded or stripped member. */ }
            }
            // Watched and locked values are sent whichever tab is open.
            foreach (var pin in pins.Values)
                if (pin.Slot == null) Pref(pin.Id); else Field(pin.Group, pin.Slot);
            foreach (var held in locks.Values)
                if (held.Action == "pref") Pref(held.Id);
                else if (held.Slot != null) Field(held.Action, held.Slot);
            if (view == "" || view == "pref") foreach (string key in keys) Pref(key);
            if (view == "" || view == "field") foreach (var slot in slots.Values) Field("field", slot);
            if (view == "" || view == "match")
                for (int i = 0; i < found.Count && i < Shown; i++) Field("match", found[i]);
            return rows.ToArray();
        }

        private sealed class Pin
        {
            public string Group, Id;
            public Slot Slot;
        }

        private void SetPin(Command cmd)
        {
            int split = cmd.id.IndexOf(' ');
            string group = cmd.id.Substring(0, split), id = cmd.id.Substring(split + 1);
            if (cmd.value != "true") { pins.Remove(cmd.id); return; }
            pins[cmd.id] = new Pin { Group = group, Id = id, Slot = group == "pref" ? null : FindSlot(group, id) };
        }

        private Slot FindSlot(string group, string id)
        {
            if (pins.TryGetValue(group + " " + id, out var pin) && pin.Slot != null && pin.Slot.Target) return pin.Slot;
            Slot slot = null;
            if (group == "field") slots.TryGetValue(id, out slot);
            else if (group == "match") slot = found.Find(s => s.Id == id);
            if (slot == null && locks.TryGetValue(group + ":" + id, out var held)) slot = held.Slot;
            if (slot == null || !slot.Target) throw new ArgumentException("This value disappeared. Scan again.");
            return slot;
        }

        private sealed class Lock
        {
            public string Action, Id;
            public object Value;
            public Slot Slot;
        }

        private void SetLock(Command cmd)
        {
            string key = cmd.action + "\n" + cmd.id;
            if (cmd.op != "lock") { locks.Remove(key); return; }
            var value = Parse(cmd.kind, cmd.value);
            if (cmd.action == "scale") CheckScale((float)value);
            Slot slot = null;
            if (cmd.action == "field" || cmd.action == "match")
            {
                // Keep the slot so the lock outlives another scan.
                slot = locks.TryGetValue(key, out var held) && held.Slot != null && held.Slot.Target
                    ? held.Slot : FindSlot(cmd.action, cmd.id);
                if (slot.Type != value.GetType()) throw new ArgumentException("Value changed type");
            }
            locks[key] = new Lock { Action = cmd.action, Id = cmd.id, Value = value, Slot = slot };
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
                    } else if (item.Action == "pref") {
                        // Unity writes preferences to disk itself on exit.
                        if (prefs && keys.Contains(item.Id)
                            && ReadPref(item.Id, out var current) && current.GetType() == item.Value.GetType()
                            && !current.Equals(item.Value)) WritePref(item.Id, item.Value);
                    } else if (item.Slot != null && item.Slot.Target && !item.Value.Equals(item.Slot.Read())) {
                        item.Slot.Write(item.Value);
                    }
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

        private static readonly Dictionary<Type, string> Kinds = new Dictionary<Type, string> {
            { typeof(int), "Int" }, { typeof(long), "Long" }, { typeof(short), "Short" }, { typeof(sbyte), "SByte" },
            { typeof(uint), "UInt" }, { typeof(ushort), "UShort" }, { typeof(byte), "Byte" },
            { typeof(float), "Float" }, { typeof(double), "Double" }, { typeof(bool), "Bool" }, { typeof(string), "String" },
        };

        private static Row MakeRow(string id, string group, string owner, string name, object value)
        {
            return new Row { id = id, group = group, owner = owner, name = name, kind = Kinds[value.GetType()],
                value = value is float f ? f.ToString("R", Inv) : value is double d ? d.ToString("R", Inv) : Convert.ToString(value, Inv) };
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
            if (cmd.type != "unity") return;
            if (cmd.action == "scan") { DiscoverKeys(); nextScan = 0; return; }
            if (cmd.action == "class") { filter = cmd.id.Trim(); scan = null; nextScan = 0; return; }
            if (cmd.action == "find") { search = Find(new Goal(cmd.value)); return; }
            if (cmd.action == "filter") {
                if (search != null) throw new ArgumentException("The previous scan is still running");
                search = Narrow(new Goal(cmd.value));
                return;
            }
            if (cmd.action == "clear") { search = null; found.Clear(); return; }
            if (cmd.action == "scale") {
                float scale = (float)Parse("Float", cmd.value);
                CheckScale(scale);
                SetScale(scale);
                return;
            }
            if (cmd.action == "lookup") {
                if (!ReadPref(cmd.id, out _)) throw new ArgumentException("PlayerPrefs key not found");
                keys.Add(cmd.id);
                return;
            }
            object value = Parse(cmd.kind, cmd.value);
            if (cmd.action == "pref" && keys.Contains(cmd.id)
                && ReadPref(cmd.id, out var current) && current.GetType() == value.GetType()) {
                WritePref(cmd.id, value);
                PlayerPrefs.Save();
                return;
            }
            if (cmd.action == "field" || cmd.action == "match") {
                var slot = FindSlot(cmd.action, cmd.id);
                if (slot.Type == value.GetType()) { slot.Write(value); return; }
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

        private sealed class Slot
        {
            public MonoBehaviour Target;
            public MemberInfo Member;
            public Type Type;
            public string Id, Owner, ClassName;
            public int Instance;
            public object Read() => Member is FieldInfo f ? f.GetValue(Target) : ((PropertyInfo)Member).GetValue(Target, null);
            public void Write(object value)
            {
                if (Member is FieldInfo f) f.SetValue(Target, value);
                else ((PropertyInfo)Member).SetValue(Target, value, null);
            }
        }

        // Matches what a game displays: 100 finds 99.6 and 25.5 finds 25.52.
        private sealed class Goal
        {
            private readonly decimal whole;
            private readonly double number, tolerance;
            private readonly bool exact;

            public Goal(string text)
            {
                if (!double.TryParse(text, NumberStyles.Float, Inv, out number)) throw new ArgumentException("Enter a number");
                exact = decimal.TryParse(text, NumberStyles.Float, Inv, out whole);
                int dot = text.IndexOf('.');
                tolerance = 0.5 * Math.Pow(10, dot < 0 ? 0 : -(text.Length - dot - 1));
            }

            public bool Matches(Slot slot)
            {
                if (slot.Type == typeof(bool) || slot.Type == typeof(string) || !slot.Target) return false;
                try
                {
                    var value = slot.Read();
                    if (value is float f) return Math.Abs(f - number) <= tolerance;
                    if (value is double d) return Math.Abs(d - number) <= tolerance;
                    return value != null && exact && Convert.ToDecimal(value, Inv) == whole;
                }
                catch (Exception) { return false; }
            }
        }

        private IEnumerator<bool> Find(Goal goal)
        {
            found = new List<Slot>();
            var kept = new List<Slot>();
            foreach (var slot in Fields(""))
            {
                if (slot != null && kept.Count < MaxFound && goal.Matches(slot)) kept.Add(slot);
                yield return true;
            }
            found = kept;
            if (kept.Count == MaxFound) message = "Too many matches. Change the value in game and scan again.";
        }

        private IEnumerator<bool> Narrow(Goal goal)
        {
            var kept = new List<Slot>();
            foreach (var slot in found)
            {
                if (goal.Matches(slot)) kept.Add(slot);
                yield return true;
            }
            found = kept;
        }

        private IEnumerator<bool> ScanFields()
        {
            var next = new Dictionary<string, Slot>();
            foreach (var slot in Fields(filter))
            {
                if (slot != null)
                {
                    if (next.Count >= MaxFields)
                    {
                        message = "Showing the first " + MaxFields + " fields. Find a class or object by name.";
                        break;
                    }
                    next[slot.Id] = slot;
                }
                yield return true;
            }
            slots = next;
        }

        private static readonly Dictionary<Type, List<KeyValuePair<MemberInfo, Type>>> Layouts =
            new Dictionary<Type, List<KeyValuePair<MemberInfo, Type>>>();

        private static List<KeyValuePair<MemberInfo, Type>> Layout(Type type)
        {
            if (Layouts.TryGetValue(type, out var list)) return list;
            const BindingFlags flags = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.DeclaredOnly;
            list = new List<KeyValuePair<MemberInfo, Type>>();
            for (var t = type; t != null && t != typeof(MonoBehaviour); t = t.BaseType)
            {
#if NET6_0
                // Only generated field accessors, never arbitrary game properties.
                foreach (var member in t.GetProperties(flags))
                {
                    if (!member.CanRead || !member.CanWrite || member.GetIndexParameters().Length != 0 ||
                        t.GetField("NativeFieldInfoPtr_" + member.Name, BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.Public) == null) continue;
                    var fieldType = member.PropertyType;
#else
                foreach (var member in t.GetFields(flags))
                {
                    if (member.IsInitOnly || member.IsLiteral) continue;
                    var fieldType = member.FieldType;
#endif
                    if (Kinds.ContainsKey(fieldType)) list.Add(new KeyValuePair<MemberInfo, Type>(member, fieldType));
                }
            }
            return Layouts[type] = list;
        }

#if NET6_0
        // Game type and its cast, or null for types without a usable wrapper.
        private static readonly Dictionary<string, KeyValuePair<Type, MethodInfo>?> Casts =
            new Dictionary<string, KeyValuePair<Type, MethodInfo>?>();

        private static MonoBehaviour Resolve(MonoBehaviour raw, out Type type)
        {
            type = null;
            var native = raw.GetIl2CppType();
            string name = native.AssemblyQualifiedName;
            if (!Casts.TryGetValue(name, out var cast))
            {
                var managed = Type.GetType(native.FullName + ", " + native.Assembly.GetName().Name, false);
                if (managed != null && typeof(MonoBehaviour).IsAssignableFrom(managed))
                    cast = new KeyValuePair<Type, MethodInfo>(managed, typeof(Il2CppInterop.Runtime.InteropTypes.Il2CppObjectBase)
                        .GetMethod("TryCast").MakeGenericMethod(managed));
                Casts[name] = cast;
            }
            if (cast == null) return null;
            type = cast.Value.Key;
            return (MonoBehaviour)cast.Value.Value.Invoke(raw, null);
        }
#endif

        // Yields null between objects so the caller can stop for this frame.
        private static IEnumerable<Slot> Fields(string filter)
        {
#if NET6_0
            var objects = UnityEngine.Object.FindObjectsOfType(Il2CppType.Of<MonoBehaviour>());
            for (int i = 0; i < objects.Length; i++)
#else
            var objects = UnityEngine.Object.FindObjectsOfType<MonoBehaviour>();
            for (int i = 0; i < objects.Length; i++)
#endif
            {
                yield return null;
                MonoBehaviour target = null;
                Type type = null;
                string owner = null;
                int instance = 0;
                try
                {
#if NET6_0
                    var raw = objects[i] == null ? null : objects[i].TryCast<MonoBehaviour>();
                    if (!raw) continue;
                    target = Resolve(raw, out type);
#else
                    target = objects[i];
                    if (target) type = target.GetType();
#endif
                    if (!target || !target.isActiveAndEnabled || type.Namespace == typeof(Bridge).Namespace) continue;
                    if (Layout(type).Count == 0) continue;
                    instance = target.GetInstanceID();
                    owner = target.gameObject.name;
                    if (filter != "" && type.FullName.IndexOf(filter, StringComparison.OrdinalIgnoreCase) < 0
                        && owner.IndexOf(filter, StringComparison.OrdinalIgnoreCase) < 0) continue;
                }
                catch (Exception) { continue; /* Unsupported wrapper or destroyed object. */ }
                foreach (var item in Layout(type))
                    yield return new Slot { Target = target, Member = item.Key, Type = item.Value, Owner = owner,
                        Instance = instance, ClassName = type.FullName,
                        Id = instance + ":" + item.Key.DeclaringType.FullName + ":" + item.Key.Name };
            }
        }
    }
}
