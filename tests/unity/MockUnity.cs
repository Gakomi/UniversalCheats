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
        public static implicit operator bool(Object obj) => obj != null;
        public static T[] FindObjectsOfType<T>() where T : Object => new T[] { (T)(Object)Program.Stats };
    }
    public class MonoBehaviour : Object
    {
        public bool isActiveAndEnabled => true;
        public MonoBehaviour gameObject => this;
        public string name => "勇者";
        public int GetInstanceID() => 23;
    }
    public static class Application
    {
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
    public struct Scene { }
    public static class SceneManager
    {
        public static int sceneCount => 1;
        public static Scene GetActiveScene() => default;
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

class Program
{
    public static readonly PlayerStats Stats = new PlayerStats();
    public static readonly System.Diagnostics.Stopwatch Timer = System.Diagnostics.Stopwatch.StartNew();
    static int Main()
    {
        var plugin = new UniversalCheats.Plugin();
        plugin.Awake();
        bool edited = false;
        int held = 0;
        while (Timer.Elapsed.TotalSeconds < 40)
        {
            plugin.Update();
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
