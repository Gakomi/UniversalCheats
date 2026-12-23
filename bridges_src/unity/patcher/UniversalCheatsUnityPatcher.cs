using System;
using System.Collections.Generic;
using System.Reflection;
using System.Runtime.InteropServices;
using BepInEx.Logging;
using BepInEx.Preloader.Core.Patching;
using HarmonyLib;
using Il2CppInterop.Common.XrefScans;

namespace UniversalCheats
{
    // Il2CppInterop finds Class::GetDefaultFieldValue by a short byte pattern and
    // hooks the first match. In some games that is SortedList.Insert. The hook
    // passes on two of its five arguments, so the list stores a garbage pointer
    // and the game crashes later (BepInEx/Il2CppInterop issue 284). BepInEx itself
    // installs the hooks before any plugin loads, so this must be a patcher.
    [PatcherPluginInfo("io.github.gakomi.universalcheats.patcher", "UniversalCheats Patcher", "0.3.6")]
    public sealed class Patcher : BasePatcher
    {
        private const string Injection = "Il2CppInterop.Runtime.Injection.";
        private static ManualLogSource log;
        private static bool done;

        public override void Initialize()
        {
            log = Log;
            try
            {
                var setup = AccessTools.Method(Helpers, "Setup") ?? throw new MissingMethodException("Setup");
                new Harmony(Info.GUID).Patch(setup, new HarmonyMethod(typeof(Patcher), nameof(BeforeSetup)));
            }
            catch (Exception e) { log.LogWarning("Could not check the IL2CPP hooks: " + e.Message); }
        }

        private static Type Helpers =>
            typeof(Il2CppInterop.Runtime.IL2CPP).Assembly.GetType(Injection + "InjectorHelpers", true);

        private static void BeforeSetup()
        {
            if (done) return;
            done = true;
            try
            {
                var hook = AccessTools.Field(Helpers, "GetFieldDefaultValueHook").GetValue(null);
                var target = (IntPtr)AccessTools.Method(hook.GetType(), "FindTargetMethod").Invoke(hook, null);
                if (target != IntPtr.Zero && Reachable().Contains(target)) return;
                // Only injected enums need this hook. Mark it as already applied.
                AccessTools.Field(hook.GetType(), "_isApplied").SetValue(hook, true);
                log.LogInfo("Skipped a hook that would have corrupted this game.");
            }
            catch (Exception e) { log.LogWarning("Could not check the IL2CPP hooks: " + e); }
        }

        // The real function is only reached through direct calls from this export.
        // Methods of the game are called through pointers and never appear here.
        private static HashSet<IntPtr> Reachable()
        {
            var handle = (IntPtr)AccessTools.Field(Helpers, "Il2CppHandle").GetValue(null);
            var export = NativeLibrary.GetExport(handle, "il2cpp_field_static_get_value");
            var found = new HashSet<IntPtr> { export };
            var pending = new Stack<IntPtr>(found);
            while (pending.Count > 0)
                foreach (var target in XrefScannerLowLevel.JumpTargets(pending.Pop()))
                    if (found.Add(target)) pending.Push(target);
            return found;
        }
    }
}
