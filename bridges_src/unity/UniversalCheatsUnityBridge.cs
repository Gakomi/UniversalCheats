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
        public override void Load() { if (Bridge.Enabled) AddComponent<Driver>(); }
    }

    public sealed class Driver : MonoBehaviour
    {
        public Driver(IntPtr pointer) : base(pointer) { }
#else
    public sealed class Plugin : BaseUnityPlugin
    {
#endif
        private Bridge bridge;
        public void Awake() { if (Bridge.Enabled) bridge = new Bridge(); }
        public void Update() => bridge?.Tick();
        public void OnDestroy() => bridge?.Stop();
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
        private static readonly string PathToken = Environment.GetEnvironmentVariable("UNIVERSALCHEATS_SESSION");
        public static bool Enabled => PathToken != null && System.Text.RegularExpressions.Regex.IsMatch(PathToken, @"^/[0-9a-f]{48}\z");
        private static readonly CultureInfo Inv = CultureInfo.InvariantCulture;
        private readonly CancellationTokenSource stop = new CancellationTokenSource();
        private readonly ConcurrentQueue<Command> commands = new ConcurrentQueue<Command>();
        private readonly HashSet<string> keys = new HashSet<string>();
        private readonly Dictionary<string, Slot> slots = new Dictionary<string, Slot>();
        private readonly Dictionary<string, Lock> locks = new Dictionary<string, Lock>();
        private Frame latest;
        private float nextScan, nextSnapshot, nextPrefs;
        private float? originalScale, appliedScale;
        private string message = "";
        private bool scanned, stopped;

        public Bridge() { Task.Run(Exchange); }

        private async Task Exchange()
        {
            using (var socket = new ClientWebSocket())
            try
            {
                var token = stop.Token;
                await socket.ConnectAsync(new Uri("ws://127.0.0.1:18492" + PathToken), token);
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
            catch (WebSocketException e) when (e.WebSocketErrorCode == WebSocketError.ConnectionClosedPrematurely) { }
            catch (Exception e) { if (!stop.IsCancellationRequested) Console.WriteLine("UniversalCheats: " + e.Message); }
            finally { stop.Cancel(); }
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
            if (originalScale.HasValue && Time.timeScale == appliedScale) Time.timeScale = originalScale.Value;
            originalScale = null;
            slots.Clear();
            locks.Clear();
        }

        public void Tick()
        {
            if (stop.IsCancellationRequested) { Stop(); return; }
            var now = Time.realtimeSinceStartup;
            if (!scanned) { scanned = true; DiscoverKeys(); }
            if (now >= nextScan) {
                nextScan = now + 3;
                try { ScanObjects(); } catch (Exception e) { message = "Scan: " + e.Message; }
            }
            while (commands.TryDequeue(out var cmd))
            {
                try {
                    if (cmd.op != null) { SetLock(cmd); continue; }
                    message = "";
                    Apply(cmd);
                }
                catch (Exception e) { message = e.Message; }
                nextSnapshot = 0;
            }
            Hold(now);
            if (now < nextSnapshot) return;
            nextSnapshot = now + 0.35f;
            var rows = new List<Row>();
            foreach (string key in keys)
            {
                try {
                    if (PlayerPrefs.HasKey(key) && ReadPref(key, out var value))
                        rows.Add(MakeRow(key, "pref", "", key, value));
                } catch (Exception e) { message = "PlayerPrefs: " + e.Message; }
            }
            foreach (var item in slots)
            {
                var slot = item.Value;
                if (!slot.Target) continue;
                try {
                    var value = slot.Read();
                    if (value == null) continue;
                    var row = MakeRow(item.Key, "field", slot.Owner, slot.Member.Name, value);
                    row.className = slot.Target.GetType().FullName;
                    row.instance = slot.Target.GetInstanceID();
                    rows.Add(row);
                } catch (Exception) { /* Scene unloaded or stripped member. */ }
            }
            var snapshot = new Snapshot { scale = Time.timeScale, rows = rows.ToArray(), message = message };
            Interlocked.Exchange(ref latest, new Frame { unity = snapshot });
        }

        private sealed class Lock
        {
            public string Action, Id;
            public object Value;
        }

        private void SetLock(Command cmd)
        {
            string key = cmd.action + "\n" + cmd.id;
            if (cmd.op != "lock") { locks.Remove(key); return; }
            var value = Parse(cmd.kind, cmd.value);
            if (cmd.action == "scale") CheckScale((float)value);
            locks[key] = new Lock { Action = cmd.action, Id = cmd.id, Value = value };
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
                        if (prefs && keys.Contains(item.Id) && PlayerPrefs.HasKey(item.Id)
                            && ReadPref(item.Id, out var current) && current.GetType() == item.Value.GetType()
                            && !current.Equals(item.Value)) WritePref(item.Id, item.Value);
                    } else if (slots.TryGetValue(item.Id, out var slot) && slot.Target
                        && slot.Type == item.Value.GetType() && !item.Value.Equals(slot.Read())) {
                        slot.Write(item.Value);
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

        private static string Kind(Type type) => type == typeof(int) ? "Int" :
            type == typeof(float) ? "Float" : type == typeof(bool) ? "Bool" :
            type == typeof(string) ? "String" : null;

        private static Row MakeRow(string id, string group, string owner, string name, object value)
        {
            return new Row { id = id, group = group, owner = owner, name = name,
                kind = Kind(value.GetType()), value = value is float f ? f.ToString("R", Inv) : Convert.ToString(value, Inv) };
        }

        private static object Parse(string kind, string text)
        {
            switch (kind)
            {
                case "Int": return int.Parse(text, NumberStyles.Integer, Inv);
                case "Float":
                    float f = float.Parse(text, NumberStyles.Float, Inv);
                    if (!float.IsInfinity(f) && !float.IsNaN(f)) return f;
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
            if (cmd.action == "scale") {
                float scale = (float)Parse("Float", cmd.value);
                CheckScale(scale);
                SetScale(scale);
                return;
            }
            if (cmd.action == "lookup") {
                if (!PlayerPrefs.HasKey(cmd.id)) throw new ArgumentException("PlayerPrefs key not found");
                keys.Add(cmd.id);
                return;
            }
            object value = Parse(cmd.kind, cmd.value);
            if (cmd.action == "pref" && keys.Contains(cmd.id) && PlayerPrefs.HasKey(cmd.id)
                && ReadPref(cmd.id, out var current) && current.GetType() == value.GetType()) {
                WritePref(cmd.id, value);
                PlayerPrefs.Save();
                return;
            }
            if (cmd.action == "field" && slots.TryGetValue(cmd.id, out var slot) && slot.Target
                && slot.Type == value.GetType()) {
                slot.Write(value);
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
                            if (PlayerPrefs.HasKey(plain)) keys.Add(plain);
                            else if (PlayerPrefs.HasKey(name)) keys.Add(name);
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

        private static bool ReadPref(string key, out object value)
        {
            if (PlayerPrefs.GetInt(key, 0) == PlayerPrefs.GetInt(key, 1)) value = PlayerPrefs.GetInt(key);
            else if (PlayerPrefs.GetFloat(key, 0) == PlayerPrefs.GetFloat(key, 1)) value = PlayerPrefs.GetFloat(key);
            else if (PlayerPrefs.GetString(key, "") == PlayerPrefs.GetString(key, "?")) value = PlayerPrefs.GetString(key);
            else { value = null; return false; }
            return true;
        }

        private sealed class Slot
        {
            public MonoBehaviour Target;
            public MemberInfo Member;
            public Type Type;
            public string Owner;
            public object Read() => Member is FieldInfo f ? f.GetValue(Target) : ((PropertyInfo)Member).GetValue(Target);
            public void Write(object value)
            {
                if (Member is FieldInfo f) f.SetValue(Target, value);
                else ((PropertyInfo)Member).SetValue(Target, value);
            }
        }

        private void ScanObjects()
        {
            slots.Clear();
            const BindingFlags flags = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.DeclaredOnly;
#if NET6_0
            var objects = UnityEngine.Object.FindObjectsOfType(Il2CppType.Of<MonoBehaviour>());
            foreach (var raw in objects)
#else
            foreach (var raw in UnityEngine.Object.FindObjectsOfType<MonoBehaviour>())
#endif
            {
                if (!raw) continue;
                try
                {
#if NET6_0
                    var native = raw.GetIl2CppType();
                    var type = Type.GetType(native.FullName + ", " + native.Assembly.GetName().Name, false);
                    if (type == null || !typeof(MonoBehaviour).IsAssignableFrom(type)) continue;
                    var target = (MonoBehaviour)typeof(Il2CppInterop.Runtime.InteropTypes.Il2CppObjectBase)
                        .GetMethod("TryCast").MakeGenericMethod(type).Invoke(raw, null);
#else
                    var target = raw;
                    var type = raw.GetType();
#endif
                    if (!target || !target.isActiveAndEnabled || type.Namespace == typeof(Bridge).Namespace) continue;
                    int instance = target.GetInstanceID();
                    string owner = target.gameObject.name;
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
                            if (Kind(fieldType) == null) continue;
                            string id = instance + ":" + t.FullName + ":" + member.Name;
                            slots[id] = new Slot { Target = target, Member = member, Type = fieldType, Owner = owner };
                        }
                    }
                }
                catch (Exception) { /* Unsupported wrapper or destroyed object. */ }
            }
        }
    }
}
