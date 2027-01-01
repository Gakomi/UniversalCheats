// Minimal test doubles for the Mono plugin. No game files or Unity runtime needed.
using System;
using System.Collections.Generic;
using System.Threading;

namespace BepInEx
{
    public class BepInPlugin : Attribute
    {
        public BepInPlugin(string id, string name, string version) { }
    }
    public class BaseUnityPlugin : UnityEngine.MonoBehaviour { }
}

namespace UnityEngine
{
    public class Object
    {
        public bool Destroyed;
        public static implicit operator bool(Object obj) => !(obj is null) && !obj.Destroyed;
        public static T[] FindObjectsOfType<T>() where T : Object => Array.ConvertAll(Program.Objects.ToArray(), o => (T)(Object)o);
    }
    public class MonoBehaviour : Object
    {
        private static int last = 22;
        private readonly int id = ++last;
        public bool isActiveAndEnabled => true;
        public MonoBehaviour gameObject => this;
        public string name = "勇者";
        public int GetInstanceID() => id;
        public static void DontDestroyOnLoad(Object obj) { }
    }
    public enum HideFlags { None, HideAndDontSave = 61 }
    public class GameObject : Object
    {
        public HideFlags hideFlags;
        public GameObject(string name) { }
        public T AddComponent<T>() where T : MonoBehaviour, new()
        {
            var made = new T();
            Program.Driver = (UniversalCheats.Driver)(object)made;
            Program.Driver.Awake();
            return made;
        }
    }
    public class ScriptableObject : Object { }
    public struct Vector3 { public float x, y, z; }
    public static class Application
    {
        public static bool runInBackground { get; set; }
        public static string persistentDataPath => Environment.CurrentDirectory;
        public static string companyName => "UniversalCheats";
        public static string productName => "Test";
    }
    public enum FullScreenMode { ExclusiveFullScreen, FullScreenWindow, MaximizedWindow, Windowed }
    public static class Screen
    {
        public static FullScreenMode fullScreenMode { get; set; }
    }
    public static class Time
    {
        public static float timeScale = 1;
        public static float realtimeSinceStartup => (float)Program.Timer.Elapsed.TotalSeconds;
    }
    public static class PlayerPrefs
    {
        static readonly Dictionary<string,object> Values = new Dictionary<string,object> {
            {"coins", 4}, {"ratio", 0.25f}, {"name", "春"}
        };
        public static bool HasKey(string k) => Values.ContainsKey(k);
        public static int GetInt(string k, int d = 0) => Values[k] is int i ? i : d;
        public static float GetFloat(string k, float d = 0) => Values[k] is float f ? f : d;
        public static string GetString(string k, string d = "") => Values[k] as string ?? d;
        public static void SetInt(string k, int v) => Values[k] = v;
        public static void SetFloat(string k, float v) => Values[k] = v;
        public static void SetString(string k, string v) => Values[k] = v;
        public static void Save() { }
    }
}

namespace UnityEngine.SceneManagement
{
    public struct Scene
    {
        public int Number;
        public override int GetHashCode() => Number;
    }
    public static class SceneManager
    {
        public static int Number;
        public static int sceneCount => 1;
        public static Scene GetActiveScene() => new Scene { Number = Number };
    }
}

class PlayerStats : UnityEngine.MonoBehaviour
{
    public int hp = 42;
    public bool active = true;
    public float speed = 1.5f;
    public string title = "王";
    public readonly int immutable = 12;
}

// --- A game to search ---

enum Mode : byte { Walking = 1, Running = 2 }
struct Cost { public int gold; public int[] parts; }
class Item { public string label; public int count; public Cost cost; }
class Stats { public int mana = 100; public List<Item> items = new List<Item>(); public Stats self; public Action changed = () => { }; }
class Settings : UnityEngine.ScriptableObject { public int difficulty = 100; }
class Hero : UnityEngine.MonoBehaviour
{
    public int hp = 100, maxHp = 100;
    public float speed = 3.5f;
    public Mode mode = Mode.Walking;
    public string title = "Knight";
    public UnityEngine.Vector3 place = new UnityEngine.Vector3 { x = 1.5f, y = 2.5f, z = 100 };
    public bool alive = true;
    public ulong score = 5000000000;
    public int Level { get; set; } = 7;
    public Stats stats = new Stats();
    public Settings settings = new Settings();
    public int[] scores = { 1, 2, 100 };
    public readonly int constant = 100;
    // Neither other components nor what no script can change
    public UnityEngine.MonoBehaviour enemy;
    public object anything, target;
}
class Wolf : UnityEngine.MonoBehaviour { public int hp = 100; public bool angry; }
class Store : UnityEngine.MonoBehaviour { public List<int[]> more = new List<int[]>(); }
// Only the Mono runtime can tell whether a class with first values was started.
static class Bank { public static int gold; [ThreadStatic] public static int hidden; public const int Fixed = 100; }
class Singleton<T> { public static T instance; }
class Manager : Singleton<Manager> { public int karma = 100; }
// Reading its field would start it, which only the game may do.
class Lazy
{
    public static int value;
    static Lazy() { value = 100; Program.Started = true; }
}

static class Game
{
    static Hero hero;
    static readonly List<Wolf> wolves = new List<Wolf>();

    public static void Start()
    {
        Program.Objects.Clear();
        hero = new Hero { name = "Hero" };
        hero.stats.items.Add(new Item { label = "Potion", count = 3, cost = new Cost { gold = 100, parts = new[] { 9 } } });
        hero.stats.items.Add(new Item { label = "Rope", count = 100 });
        // In a circle, and to something that is found elsewhere.
        hero.stats.self = hero.stats;
        hero.anything = hero.stats;
        Program.Objects.Add(hero);
        for (int i = 1; i <= 3; i++) wolves.Add(new Wolf { name = "Wolf " + i });
        hero.enemy = wolves[0];
        hero.target = wolves[1];
        Program.Objects.AddRange(wolves);
        Manager.instance = new Manager();
        Bank.gold = Bank.hidden = 100;
    }

    static void Destroy(UnityEngine.MonoBehaviour target)
    {
        target.Destroyed = true;
        Program.Objects.Remove(target);
    }

    static void Do(string what, string value)
    {
        switch (what)
        {
            case "hp": hero.hp = int.Parse(value); break;
            case "speed": hero.speed = float.Parse(value, System.Globalization.CultureInfo.InvariantCulture); break;
            case "mode": hero.mode = (Mode)Enum.Parse(typeof(Mode), value); break;
            case "mana": hero.stats.mana = int.Parse(value); break;
            case "gold": Bank.gold = int.Parse(value); break;
            case "wolf": wolves[value[0] - '1'].hp = int.Parse(value.Substring(2)); break;
            case "angry": wolves[int.Parse(value) - 1].angry = true; break;
            case "sell": hero.stats.items.RemoveAt(int.Parse(value)); break;
            case "stats": hero.stats = new Stats { mana = int.Parse(value) }; break;
            case "settings": hero.settings.Destroyed = true; break;
            case "kill": Destroy(wolves[int.Parse(value) - 1]); break;
            case "fill":
                var store = new Store { name = "Store" };
                for (int i = 0; i < 40; i++)
                {
                    var part = new int[5000];
                    Array.Fill(part, 7);
                    store.more.Add(part);
                }
                Program.Objects.Add(store);
                break;
            case "scene":
                UnityEngine.SceneManagement.SceneManager.Number++;
                foreach (var target in Program.Objects.ToArray()) Destroy(target);
                Program.Objects.Add(hero = new Hero { name = "Hero", hp = int.Parse(value) });
                break;
            default: throw new Exception(what);
        }
    }

    // What the test wants to happen.
    public static void Step()
    {
        if (!System.IO.File.Exists("do")) return;
        foreach (var line in System.IO.File.ReadAllLines("do")) Do(line.Split(' ')[0], line.Substring(line.IndexOf(' ') + 1));
        System.IO.File.Delete("do");
    }

    // The rules which all bridges share.
    public static void Rules()
    {
        int count = 0;
        var inv = System.Globalization.CultureInfo.InvariantCulture;
        foreach (var line in System.IO.File.ReadAllLines("rules.txt"))
        {
            if (line == "" || line[0] == '#') continue;
            var parts = Array.ConvertAll(line.Split('|'), part => part.Trim());
            var goal = new UniversalCheats.ScanGoal(new UniversalCheats.Command {
                mode = parts[0], value = parts[1], tolerance = parts[2], kind = parts[3], step = parts[4] });
            // Unity has no names of its own.
            var kind = (UniversalCheats.Kind)Enum.Parse(typeof(UniversalCheats.Kind), parts[5] == "Name" ? "String" : parts[5]);
            if (parts[5] == "Name" && parts[3] != "Name" && parts[3] != "" && parts[3] != "Text") continue;
            UniversalCheats.Sample Sample(string text)
            {
                if (kind == UniversalCheats.Kind.String) return UniversalCheats.Sample.Of(text);
                if (kind == UniversalCheats.Kind.Bool) return UniversalCheats.Sample.Of(text == "true" ? 1 : 0);
                if (kind == UniversalCheats.Kind.Enum) return UniversalCheats.Sample.Of(long.Parse(text.Split(':')[0]));
                if (kind == UniversalCheats.Kind.Float) return UniversalCheats.Sample.Of((double)float.Parse(text, inv));
                if (kind == UniversalCheats.Kind.Double) return UniversalCheats.Sample.Of(double.Parse(text, inv));
                return UniversalCheats.Sample.Of(long.Parse(text));
            }
            UniversalCheats.Sample? last = null;
            if (parts[4] == "next") last = Sample(parts[6]);
            bool kept = goal.Keeps(kind, Sample(parts[7]), last, _ => parts[7].Split(':')[1]);
            if (kept != (parts[8] == "yes")) throw new Exception(line);
            count++;
        }
        if (count < 90) throw new Exception("Only " + count + " rules");
    }
}

class Program
{
    public static readonly PlayerStats Stats = new PlayerStats();
    public static readonly List<UnityEngine.MonoBehaviour> Objects = new List<UnityEngine.MonoBehaviour> { Stats };
    public static bool Started;
    public static UniversalCheats.Driver Driver;
    public static readonly System.Diagnostics.Stopwatch Timer = System.Diagnostics.Stopwatch.StartNew();
    static int Main()
    {
        bool game = System.IO.File.Exists("rules.txt");
        if (game) { Game.Rules(); Game.Start(); }
        var plugin = new UniversalCheats.Plugin();
        plugin.Awake();
        // Some games destroy what they do not know. The plugin has to return.
        var first = Driver;
        first.OnDestroy();
        if (Driver == first) throw new Exception("The plugin did not return");
        bool edited = false;
        int held = 0;
        double slowest = 0;
        while (Timer.Elapsed.TotalSeconds < 60)
        {
            var before = Timer.Elapsed;
            Driver.Update();
            // The first frames compile everything.
            if (before.TotalSeconds > 3) slowest = Math.Max(slowest, (Timer.Elapsed - before).TotalMilliseconds);
            if (game)
            {
                Game.Step();
                if (Started) throw new Exception("The plugin has started a class");
                if (System.IO.File.Exists("end")) { Console.Error.WriteLine("Longest pause of the game: " + slowest + " ms"); return 0; }
            }
            // Fight the locks every frame. Resends alone could not keep up.
            if (Stats.hp == 77) {
                held = UnityEngine.Time.timeScale == 3 ? held + 1 : 0;
                Stats.hp = 1;
                UnityEngine.Time.timeScale = held < 20 ? 0.5f : 3;
                if (held == 20) System.IO.File.WriteAllText("held", "ok");
            }
            if (UnityEngine.Time.timeScale == 2) edited = true;
            if (edited && UnityEngine.Time.timeScale == 1) {
                System.IO.File.WriteAllText("restored", "ok");
                return 0;
            }
            Thread.Sleep(10);
        }
        return 1;
    }
}
