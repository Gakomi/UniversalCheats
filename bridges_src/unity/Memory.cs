// The values of a running game: which ones a class has, and how to find one again.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using UnityEngine;
#if NET6_0
using Il2CppInterop.Runtime;
using Ref = System.IntPtr;
#else
using System.Collections;
using System.Threading.Tasks;
using Ref = System.Object;
#endif

namespace UniversalCheats
{
    // One value or reference in a class, struct or element of a list. Fields are read
    // from memory, so neither a property nor any other game code runs.
    internal sealed class Member
    {
        public string Name, Declaring;
        public Kind Kind;
        /// Declared by a class of the engine.
        public bool Engine;
        /// Part of a vector of the engine.
        public bool Vector;
        public Func<long, string> NameOf;
#if NET6_0
        public int Offset;
        /// The type of an enum's number.
        public Kind Number;
        public Dictionary<long, string> Names;

        public unsafe Ref Follow(Ref from) => *(IntPtr*)(from + Offset);

        public unsafe bool Read(Ref from, out Sample value)
        {
            var at = from + Offset;
            value = default;
            switch (Kind == Kind.Enum ? Number : Kind)
            {
                case Kind.Bool: value.Whole = *(byte*)at != 0 ? 1 : 0; return true;
                case Kind.SByte: value.Whole = *(sbyte*)at; return true;
                case Kind.Byte: value.Whole = *(byte*)at; return true;
                case Kind.Short: value.Whole = *(short*)at; return true;
                case Kind.UShort: value.Whole = *(ushort*)at; return true;
                case Kind.Int: value.Whole = *(int*)at; return true;
                case Kind.UInt: value.Whole = *(uint*)at; return true;
                case Kind.Long: value.Whole = *(long*)at; return true;
                case Kind.ULong: value.Whole = *(long*)at; return value.Whole >= 0;
                case Kind.Float: value = Sample.Of((double)*(float*)at); return true;
                case Kind.Double: value = Sample.Of(*(double*)at); return true;
            }
            var text = *(IntPtr*)at;
            if (text == IntPtr.Zero || IL2CPP.il2cpp_string_length(text) > Slot.MaxText) return false;
            value.Text = IL2CPP.Il2CppStringToManaged(text);
            return true;
        }

        public unsafe void Write(Ref owner, Ref from, Sample value)
        {
            var at = from + Offset;
            switch (Kind == Kind.Enum ? Number : Kind)
            {
                case Kind.Bool: case Kind.SByte: case Kind.Byte: *(byte*)at = unchecked((byte)value.Whole); break;
                case Kind.Short: case Kind.UShort: *(ushort*)at = unchecked((ushort)value.Whole); break;
                case Kind.Int: case Kind.UInt: *(uint*)at = unchecked((uint)value.Whole); break;
                case Kind.Long: case Kind.ULong: *(long*)at = value.Whole; break;
                case Kind.Float: *(float*)at = (float)value.Real; break;
                case Kind.Double: *(double*)at = value.Real; break;
                // The garbage collector must learn about new references.
                default: IL2CPP.il2cpp_gc_wbarrier_set_field(owner, at, IL2CPP.ManagedStringToIl2Cpp(value.Text)); break;
            }
        }

        public bool Choose(string text, out long number)
        {
            foreach (var choice in Names)
                if (string.Equals(choice.Value, text, StringComparison.OrdinalIgnoreCase)) { number = choice.Key; return true; }
            return long.TryParse(text, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out number) && Names.ContainsKey(number);
        }
#else
        /// The fields to go through, more than one inside structs.
        public FieldInfo[] Path;
        public Type Type;

        public Ref Follow(Ref from)
        {
            foreach (var field in Path) from = field.GetValue(from);
            return from;
        }

        public bool Read(Ref from, out Sample value)
        {
            value = default;
            var now = Follow(from);
            switch (Kind)
            {
                case Kind.Bool: value.Whole = (bool)now ? 1 : 0; return true;
                case Kind.SByte: value.Whole = (sbyte)now; return true;
                case Kind.Byte: value.Whole = (byte)now; return true;
                case Kind.Short: value.Whole = (short)now; return true;
                case Kind.UShort: value.Whole = (ushort)now; return true;
                case Kind.Int: value.Whole = (int)now; return true;
                case Kind.UInt: value.Whole = (uint)now; return true;
                case Kind.Long: value.Whole = (long)now; return true;
                case Kind.ULong: value.Whole = unchecked((long)(ulong)now); return value.Whole >= 0;
                case Kind.Float: value = Sample.Of((double)(float)now); return true;
                case Kind.Double: value = Sample.Of((double)now); return true;
                case Kind.Enum:
                    if (Enum.GetUnderlyingType(Type) != typeof(ulong)) value.Whole = Convert.ToInt64(now, CultureInfo.InvariantCulture);
                    else value.Whole = unchecked((long)Convert.ToUInt64(now, CultureInfo.InvariantCulture));
                    return true;
            }
            value.Text = (string)now;
            return value.Text != null && value.Text.Length <= Slot.MaxText;
        }

        private object Box(Sample value)
        {
            var inv = CultureInfo.InvariantCulture;
            switch (Kind)
            {
                case Kind.Bool: return value.Whole != 0;
                case Kind.Enum: return Enum.ToObject(Type, value.Whole);
                case Kind.Float: return (float)value.Real;
                case Kind.Double: return value.Real;
                case Kind.String: return value.Text;
                default: return Convert.ChangeType(value.Whole, Type, inv);
            }
        }

        /// Returns what the element of a list has to be replaced with.
        public object Write(Ref from, Sample value) => Put(from, 0, Box(value));

        private object Put(object at, int step, object value)
        {
            if (step == Path.Length) return value;
            var field = Path[step];
            // A struct is a copy, which has to be stored again.
            if (step + 1 < Path.Length) value = Put(field.GetValue(at), step + 1, value);
            field.SetValue(at, value);
            return at;
        }

        public bool Choose(string text, out long number)
        {
            number = 0;
            foreach (var name in Enum.GetNames(Type))
                if (string.Equals(name, text, StringComparison.OrdinalIgnoreCase) || Enum.Format(Type, Enum.Parse(Type, name), "d") == text)
                {
                    var choice = Enum.Parse(Type, name);
                    number = Enum.GetUnderlyingType(Type) == typeof(ulong) ? unchecked((long)Convert.ToUInt64(choice)) : Convert.ToInt64(choice);
                    return true;
                }
            return false;
        }
#endif

        public string Show(Sample value)
        {
            var inv = CultureInfo.InvariantCulture;
            switch (Kind)
            {
                case Kind.Bool: return value.Whole != 0 ? "True" : "False";
                case Kind.Float: return ((float)value.Real).ToString("R", inv);
                case Kind.Double: return value.Real.ToString("R", inv);
                case Kind.Enum: return NameOf(value.Whole);
                case Kind.String: return value.Text;
                default: return value.Whole.ToString(inv);
            }
        }

        // The range was checked, as the text belongs to a value of this type.
        public Sample Parse(string text)
        {
            var inv = CultureInfo.InvariantCulture;
            const NumberStyles whole = NumberStyles.Integer;
            switch (Kind)
            {
                case Kind.Bool: return Sample.Of(bool.Parse(text) ? 1 : 0);
                case Kind.SByte: return Sample.Of((long)sbyte.Parse(text, whole, inv));
                case Kind.Byte: return Sample.Of((long)byte.Parse(text, whole, inv));
                case Kind.Short: return Sample.Of((long)short.Parse(text, whole, inv));
                case Kind.UShort: return Sample.Of((long)ushort.Parse(text, whole, inv));
                case Kind.Int: return Sample.Of((long)int.Parse(text, whole, inv));
                case Kind.UInt: return Sample.Of((long)uint.Parse(text, whole, inv));
                case Kind.Long: return Sample.Of(long.Parse(text, whole, inv));
                case Kind.ULong: return Sample.Of(checked((long)ulong.Parse(text, whole, inv)));
                case Kind.Float: return Finite(float.Parse(text, NumberStyles.Float, inv));
                case Kind.Double: return Finite(double.Parse(text, NumberStyles.Float, inv));
                case Kind.Enum:
                    if (Choose(text.Trim(), out long number)) return Sample.Of(number);
                    throw new ArgumentException("This choice does not exist. Enter one of its names.");
                default: return Sample.Of(text);
            }
        }

        private static Sample Finite(double value)
        {
            if (double.IsInfinity(value) || double.IsNaN(value)) throw new ArgumentException("Invalid value");
            return Sample.Of(value);
        }
    }

    // What there is to read in a class, in its static fields or in the elements of an
    // array or List<T>.
    internal sealed partial class Layout
    {
        public string Name;
        /// The members belong to each element.
        public bool Many;
        /// A MonoBehaviour, which is a root of its own and not part of another one.
        public bool Component;
        public readonly List<Member> Values = new List<Member>(), Links = new List<Member>();
        public bool Empty => Values.Count == 0 && Links.Count == 0;

        /// Whether a class with such a name declares any of it.
        public bool Declares(Func<string, bool> fits)
            => Values.Exists(member => fits(member.Declaring)) || Links.Exists(member => fits(member.Declaring));

        // Engine and interface classes hold thousands of values which are not part
        // of the game. They are listed only when looked up by name.
        private static readonly string[] EngineSpaces = { "UnityEngine", "Unity", "TMPro", "System", "Il2CppSystem", "Mono", "Microsoft" };
        private static readonly string[] Vectors = { "Vector2", "Vector3", "Vector4", "Vector2Int", "Vector3Int" };
        private const int MaxStructs = 4;

        public static bool IsEngine(string name)
        {
            if (name.IndexOf('<') >= 0) return true; // Generated by the compiler.
            foreach (var space in EngineSpaces)
                if (name.StartsWith(space + ".", StringComparison.Ordinal)) return true;
            return false;
        }

        private static bool IsVector(string name) => name.StartsWith("UnityEngine.", StringComparison.Ordinal)
            && Array.IndexOf(Vectors, name.Substring(12)) >= 0;

        // Libraries of the engine, and those which come with this plugin.
        private static bool IsLibrary(string file)
        {
            foreach (var name in new[] { "mscorlib", "netstandard", "BepInEx", "0Harmony", "MonoMod", "UniversalCheats", "Il2Cppmscorlib" })
                if (file.StartsWith(name, StringComparison.Ordinal)) return true;
            return file == "System" || IsEngine(file + ".");
        }

        private static string Joined(string prefix, string name) => prefix == "" ? name : name == "" ? prefix : prefix + "." + name;
    }

#if NET6_0
    internal sealed partial class Layout
    {
        private static readonly Dictionary<IntPtr, Layout> Known = new Dictionary<IntPtr, Layout>();
        private static readonly int ArrayStart = Il2CppArrayStart();
        private static readonly int NativePointer = OffsetOf(IL2CPP.GetIl2CppClass("UnityEngine.CoreModule.dll", "UnityEngine", "Object"), "m_CachedPtr");
        private const int Header = 2 * 8;

        // Il2CppTypeEnum values of the plain types.
        private static readonly Dictionary<int, Kind> Scalars = new Dictionary<int, Kind> {
            { 0x02, Kind.Bool }, { 0x04, Kind.SByte }, { 0x05, Kind.Byte }, { 0x06, Kind.Short }, { 0x07, Kind.UShort },
            { 0x08, Kind.Int }, { 0x09, Kind.UInt }, { 0x0a, Kind.Long }, { 0x0b, Kind.ULong },
            { 0x0c, Kind.Float }, { 0x0d, Kind.Double }, { 0x0e, Kind.String },
        };
        private const int ValueType = 0x11, ClassType = 0x12, Generic = 0x15, ObjectType = 0x1c, ArrayType = 0x1d;

        private IntPtr type;
        private int stride, items = -1, size;
        private bool unity;

        [DllImport("GameAssembly", CallingConvention = CallingConvention.Cdecl)]
        private static extern int il2cpp_array_object_header_size();
        [DllImport("GameAssembly", CallingConvention = CallingConvention.Cdecl)]
        private static extern IntPtr il2cpp_class_get_static_field_data(IntPtr type);

        // The class, monitor, bounds and length.
        private static int Il2CppArrayStart()
        {
            try { return il2cpp_array_object_header_size(); }
            catch (EntryPointNotFoundException) { return 4 * IntPtr.Size; }
        }

        private static string Text(IntPtr text) => Marshal.PtrToStringUTF8(text) ?? "";

        private static string NameOf(IntPtr type)
        {
            string name = Text(IL2CPP.il2cpp_class_get_name(type)), space = Text(IL2CPP.il2cpp_class_get_namespace(type));
            var outer = IL2CPP.il2cpp_class_get_declaring_type(type);
            return outer != IntPtr.Zero ? NameOf(outer) + "+" + name : space == "" ? name : space + "." + name;
        }

        private static int OffsetOf(IntPtr type, string wanted)
        {
            IntPtr position = IntPtr.Zero, field;
            while (type != IntPtr.Zero && (field = IL2CPP.il2cpp_class_get_fields(type, ref position)) != IntPtr.Zero)
                if (Text(IL2CPP.il2cpp_field_get_name(field)) == wanted) return (int)IL2CPP.il2cpp_field_get_offset(field);
            return -1;
        }

        private static int CodeOf(IntPtr type) => IL2CPP.il2cpp_type_get_type(IL2CPP.il2cpp_class_get_type(type));

        public static Layout Of(MonoBehaviour target) => Of(target.Pointer);
        public static Layout Of(Ref target) => OfType(IL2CPP.il2cpp_object_get_class(target));

        private static Layout OfType(IntPtr type)
        {
            if (Known.TryGetValue(type, out var layout)) return layout;
            Known[type] = layout = new Layout { type = type, Name = NameOf(type) };
            if (CodeOf(type) == ArrayType) { layout.AddElement(IL2CPP.il2cpp_class_get_element_class(type)); return layout; }
            if (IL2CPP.il2cpp_class_is_valuetype(type) || CodeOf(type) == 0x0e) return layout;
            if (layout.Name == "System.Collections.Generic.List`1")
            {
                layout.items = OffsetOf(type, "_items");
                layout.size = OffsetOf(type, "_size");
                IntPtr position = IntPtr.Zero, field;
                while (layout.items > 0 && layout.size > 0 && (field = IL2CPP.il2cpp_class_get_fields(type, ref position)) != IntPtr.Zero)
                    if (Text(IL2CPP.il2cpp_field_get_name(field)) == "_items")
                    {
                        layout.AddElement(IL2CPP.il2cpp_class_get_element_class(IL2CPP.il2cpp_class_from_type(IL2CPP.il2cpp_field_get_type(field))));
                        break;
                    }
                return layout;
            }
            bool asset = false;
            for (var t = type; t != IntPtr.Zero; t = IL2CPP.il2cpp_class_get_parent(t))
            {
                string name = NameOf(t);
                layout.Component |= name == "UnityEngine.MonoBehaviour";
                asset |= name == "UnityEngine.ScriptableObject";
                layout.unity |= name == "UnityEngine.Object";
                if (name == "System.Delegate") return layout;
            }
            if (!layout.Component && (IsEngine(layout.Name) || layout.unity && !asset)) return layout;
            for (var t = type; t != IntPtr.Zero; t = IL2CPP.il2cpp_class_get_parent(t))
            {
                string name = NameOf(t);
                if (name == "UnityEngine.MonoBehaviour" || name == "UnityEngine.ScriptableObject" || name == "System.Object") break;
                layout.Add(t, "", 0, 0, false, IsEngine(name), false, false);
            }
            return layout;
        }

        private void AddElement(IntPtr element)
        {
            stride = IL2CPP.il2cpp_class_array_element_size(element);
            Many = true;
            AddValue(CodeOf(element), element, "", 0, 0, NameOf(element), false, false, false);
        }

        // "start" is added to the offsets of the fields.
        private void Add(IntPtr type, string prefix, int start, int depth, bool statics, bool engine, bool vector, bool fixedValue)
        {
            string declaring = NameOf(type);
            IntPtr position = IntPtr.Zero, field;
            while ((field = IL2CPP.il2cpp_class_get_fields(type, ref position)) != IntPtr.Zero)
            {
                var flags = (FieldAttributes)IL2CPP.il2cpp_field_get_flags(field);
                if ((flags & FieldAttributes.Literal) != 0 || (flags & FieldAttributes.Static) != 0 != statics) continue;
                // Negative for fields which every thread has for itself.
                int offset = unchecked((int)IL2CPP.il2cpp_field_get_offset(field));
                if (offset < (statics ? 0 : Header)) continue;
                var of = IL2CPP.il2cpp_field_get_type(field);
                AddValue(IL2CPP.il2cpp_type_get_type(of), IL2CPP.il2cpp_class_from_type(of), Joined(prefix, Text(IL2CPP.il2cpp_field_get_name(field))),
                    start + offset, depth, declaring, engine, vector, fixedValue || depth == 0 && (flags & FieldAttributes.InitOnly) != 0);
            }
        }

        private void AddValue(int code, IntPtr type, string name, int offset, int depth, string declaring, bool engine, bool vector, bool fixedValue)
        {
            var member = new Member { Name = name, Offset = offset, Declaring = declaring, Engine = engine, Vector = vector };
            if (Scalars.TryGetValue(code, out member.Kind)) { if (!fixedValue) Values.Add(member); return; }
            if (type == IntPtr.Zero || code != ValueType && code != ClassType && code != Generic && code != ObjectType && code != ArrayType) return;
            if (!IL2CPP.il2cpp_class_is_valuetype(type)) { if (!engine && MayHold(type)) Links.Add(member); return; }
            if (IL2CPP.il2cpp_class_is_enum(type))
            {
                if (fixedValue || !Scalars.TryGetValue(IL2CPP.il2cpp_type_get_type(IL2CPP.il2cpp_class_enum_basetype(type)), out member.Number)) return;
                member.Kind = Kind.Enum;
                member.Names = ChoicesOf(type);
                member.NameOf = number => member.Names.TryGetValue(number, out var choice) ? choice : number.ToString(CultureInfo.InvariantCulture);
                Values.Add(member);
                return;
            }
            string inner = NameOf(type);
            if (depth >= MaxStructs || !IsVector(inner) && IsEngine(inner)) return;
            // Also lets IL2CPP finish the struct, which sets the offsets.
            uint align = 0;
            IL2CPP.il2cpp_class_value_size(type, ref align);
            Add(type, name, offset - Header, depth + 1, false, engine, vector || IsVector(inner), fixedValue);
        }

        private static readonly Dictionary<IntPtr, Dictionary<long, string>> Choices = new Dictionary<IntPtr, Dictionary<long, string>>();
        private static unsafe Dictionary<long, string> ChoicesOf(IntPtr type)
        {
            if (Choices.TryGetValue(type, out var names)) return names;
            Choices[type] = names = new Dictionary<long, string>();
            Scalars.TryGetValue(IL2CPP.il2cpp_type_get_type(IL2CPP.il2cpp_class_enum_basetype(type)), out var number);
            var reader = new Member { Kind = number };
            IntPtr position = IntPtr.Zero, field;
            while ((field = IL2CPP.il2cpp_class_get_fields(type, ref position)) != IntPtr.Zero)
            {
                if (((FieldAttributes)IL2CPP.il2cpp_field_get_flags(field) & FieldAttributes.Literal) == 0) continue;
                long value = 0;
                IL2CPP.il2cpp_field_static_get_value(field, &value);
                if (reader.Read((IntPtr)(&value), out var sample) && !names.ContainsKey(sample.Whole)) names[sample.Whole] = Text(IL2CPP.il2cpp_field_get_name(field));
            }
            return names;
        }

        // Whether a field of this type can lead to something of the game.
        private static bool MayHold(IntPtr type)
        {
            int code = CodeOf(type);
            string name = NameOf(type);
            var element = code == ArrayType ? IL2CPP.il2cpp_class_get_element_class(type) : IntPtr.Zero;
            if (element != IntPtr.Zero)
                return Scalars.ContainsKey(CodeOf(element)) || IL2CPP.il2cpp_class_is_valuetype(element) || MayHold(element);
            return code == ObjectType || name == "System.Collections.Generic.List`1" || name == "UnityEngine.ScriptableObject" || !IsEngine(name)
                || IL2CPP.il2cpp_class_get_parent(type) == IntPtr.Zero;
        }

        /// False for an asset which Unity has destroyed.
        public unsafe bool Loaded(Ref target) => !unity || NativePointer < 0 || *(IntPtr*)(target + NativePointer) != IntPtr.Zero;
        public static long Identity(Ref target) => target.ToInt64();
        public bool Fits(Ref target) => IL2CPP.il2cpp_object_get_class(target) == type;

        public unsafe int Count(Ref target)
        {
            if (!Many) return 1;
            if (items < 0) return (int)IL2CPP.il2cpp_array_length(target);
            var array = *(IntPtr*)(target + items);
            return array == IntPtr.Zero ? 0 : Math.Max(0, Math.Min(*(int*)(target + size), (int)IL2CPP.il2cpp_array_length(array)));
        }

        /// Where the members of an object or element begin.
        public unsafe Ref At(Ref target, int index)
        {
            if (!Many) return target;
            var array = items < 0 ? target : *(IntPtr*)(target + items);
            return array + ArrayStart + index * stride;
        }

        public void Write(Ref target, int index, Member member, Sample value) => member.Write(target, At(target, index), value);

        // --- Static fields ---

        // Null until the game uses the class, so nothing has to be started here.
        public Ref Statics => StaticData(type);

        // Unity before 2019.3 has no function for it. It is word 23 of the class since
        // 2018.3. String.Empty always exists, so it can prove that.
        private static int staticsAt = -2;
        private static unsafe IntPtr StaticData(IntPtr type)
        {
            if (staticsAt == -2)
            {
                staticsAt = 23 * IntPtr.Size;
                var text = IL2CPP.GetIl2CppClass("mscorlib.dll", "System", "String");
                try
                {
                    il2cpp_class_get_static_field_data(text);
                    staticsAt = -1;
                }
                catch (EntryPointNotFoundException)
                {
                    IntPtr empty = IntPtr.Zero, field = IL2CPP.GetIl2CppField(text, "Empty");
                    if (field != IntPtr.Zero) IL2CPP.il2cpp_field_static_get_value(field, &empty);
                    var data = *(IntPtr*)(text + staticsAt);
                    if (empty == IntPtr.Zero || data == IntPtr.Zero || *(IntPtr*)(data + OffsetOf(text, "Empty")) != empty) staticsAt = -3;
                }
            }
            return staticsAt == -1 ? il2cpp_class_get_static_field_data(type) : staticsAt < 0 ? IntPtr.Zero : *(IntPtr*)(type + staticsAt);
        }

        private static List<Layout> statics;

        /// Yields null while it works. A class counts from when the game uses it.
        public static IEnumerable<Layout> OfStatics()
        {
            if (statics == null)
            {
                var found = new List<Layout>();
                var known = new HashSet<IntPtr>();
                foreach (var image in Images())
                {
                    uint count = IL2CPP.il2cpp_image_get_class_count(image);
                    for (uint i = 0; i < count; i++)
                    {
                        AddStatics(IL2CPP.il2cpp_image_get_class(image, i), found, known);
                        yield return null;
                    }
                }
                statics = found;
            }
            foreach (var layout in statics) yield return layout;
        }

        private static unsafe List<IntPtr> Images()
        {
            var images = new List<IntPtr>();
            uint count = 0;
            var assemblies = IL2CPP.il2cpp_domain_get_assemblies(IL2CPP.il2cpp_domain_get(), ref count);
            for (uint i = 0; i < count; i++)
            {
                var image = IL2CPP.il2cpp_assembly_get_image(assemblies[i]);
                if (!IsLibrary(Text(IL2CPP.il2cpp_image_get_name(image)))) images.Add(image);
            }
            return images;
        }

        private static void AddStatics(IntPtr type, List<Layout> found, HashSet<IntPtr> known)
        {
            string name = type == IntPtr.Zero ? "`" : NameOf(type);
            // A generic class has no fields until its parameters are known. Those in
            // use, such as Singleton<Player>, are found as parents of other classes.
            if (name.IndexOf('`') >= 0 || IsEngine(name)) return;
            for (var t = type; t != IntPtr.Zero; t = IL2CPP.il2cpp_class_get_parent(t))
            {
                string declaring = NameOf(t);
                if (IsEngine(declaring)) break;
                if (t != type && declaring.IndexOf('`') < 0 || !known.Add(t)) continue;
                var layout = new Layout { type = t, Name = name };
                layout.Add(t, "", 0, 0, true, false, false, false);
                if (!layout.Empty) found.Add(layout);
            }
        }
    }
#else
    internal sealed partial class Layout
    {
        private static readonly Dictionary<Type, Layout> Known = new Dictionary<Type, Layout>();
        private static readonly Dictionary<Type, Kind> Scalars = new Dictionary<Type, Kind> {
            { typeof(bool), Kind.Bool }, { typeof(sbyte), Kind.SByte }, { typeof(byte), Kind.Byte }, { typeof(short), Kind.Short },
            { typeof(ushort), Kind.UShort }, { typeof(int), Kind.Int }, { typeof(uint), Kind.UInt }, { typeof(long), Kind.Long },
            { typeof(ulong), Kind.ULong }, { typeof(float), Kind.Float }, { typeof(double), Kind.Double }, { typeof(string), Kind.String },
        };
        private static readonly FieldInfo[] None = new FieldInfo[0];

        private Type type;
        // The array in a List<T>. The list itself notices changes, and a game which is
        // going through it would fail.
        private FieldInfo items;

        private static bool IsList(Type type) => type.IsGenericType && type.GetGenericTypeDefinition() == typeof(List<>);
        // Without the libraries that the parameters of a generic class come from.
        private static string NameOf(Type type) => type.IsGenericType ? NameOf(type.GetGenericTypeDefinition(), type) : type.FullName ?? type.Name;
        private static string NameOf(Type definition, Type type) => definition.FullName ?? type.Name;

        public static Layout Of(MonoBehaviour target) => Of((object)target);
        public static Layout Of(Ref target)
        {
            var type = target.GetType();
            if (Known.TryGetValue(type, out var layout)) return layout;
            Known[type] = layout = new Layout { type = type, Name = NameOf(type) };
            if (type.IsArray || IsList(type))
            {
                if (type.IsArray && type.GetArrayRank() != 1) return layout;
                layout.items = type.IsArray ? null : type.GetField("_items", BindingFlags.Instance | BindingFlags.NonPublic);
                if (!type.IsArray && layout.items == null) return layout;
                var element = type.IsArray ? type.GetElementType() : type.GetGenericArguments()[0];
                layout.Many = true;
                layout.AddValue(element, "", None, NameOf(element), false, false, false);
                return layout;
            }
            layout.Component = target is MonoBehaviour;
            if (type.IsValueType || target is string || target is Delegate || !layout.Component && IsEngine(layout.Name)
                || target is UnityEngine.Object && !layout.Component && !(target is ScriptableObject)) return layout;
            for (var t = type; t != null && t != typeof(MonoBehaviour) && t != typeof(ScriptableObject) && t != typeof(object); t = t.BaseType)
                layout.Add(t, "", None, false, IsEngine(NameOf(t)), false, false);
            return layout;
        }

        private void Add(Type type, string prefix, FieldInfo[] path, bool statics, bool engine, bool vector, bool fixedValue)
        {
            var flags = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly | (statics ? BindingFlags.Static : BindingFlags.Instance);
            string declaring = NameOf(type);
            foreach (var field in type.GetFields(flags))
            {
                if (field.IsLiteral || statics && field.IsDefined(typeof(ThreadStaticAttribute), false)) continue;
                var next = new FieldInfo[path.Length + 1];
                path.CopyTo(next, 0);
                next[path.Length] = field;
                AddValue(field.FieldType, Joined(prefix, field.Name), next, declaring, engine, vector, fixedValue || path.Length == 0 && field.IsInitOnly);
            }
        }

        private void AddValue(Type type, string name, FieldInfo[] path, string declaring, bool engine, bool vector, bool fixedValue)
        {
            var member = new Member { Name = name, Path = path, Declaring = declaring, Type = type, Engine = engine, Vector = vector };
            if (type.IsPointer || type.IsByRef) return;
            if (type.IsEnum)
            {
                member.Kind = Kind.Enum;
                bool large = Enum.GetUnderlyingType(type) == typeof(ulong);
                member.NameOf = number => Enum.ToObject(type, large ? (object)unchecked((ulong)number) : number).ToString();
            }
            else if (!Scalars.TryGetValue(type, out member.Kind))
            {
                if (!type.IsValueType) { if (!engine && MayHold(type)) Links.Add(member); return; }
                string inner = NameOf(type);
                if (path.Length <= MaxStructs && (IsVector(inner) || !IsEngine(inner)))
                    Add(type, name, path, false, engine, vector || IsVector(inner), fixedValue);
                return;
            }
            if (!fixedValue) Values.Add(member);
        }

        // Whether a field of this type can lead to something of the game.
        private static bool MayHold(Type type)
        {
            if (type.IsArray || IsList(type))
            {
                var element = type.IsArray ? type.GetElementType() : type.GetGenericArguments()[0];
                return Scalars.ContainsKey(element) || element.IsValueType || MayHold(element);
            }
            if (type.IsInterface || type == typeof(object) || type == typeof(ScriptableObject)) return true;
            if (typeof(Delegate).IsAssignableFrom(type) || IsEngine(NameOf(type))) return false;
            return !typeof(UnityEngine.Object).IsAssignableFrom(type) || typeof(ScriptableObject).IsAssignableFrom(type);
        }

        /// False for an asset which Unity has destroyed.
        public bool Loaded(Ref target) => !(target is UnityEngine.Object asset) || asset;
        public static long Identity(Ref target) => RuntimeHelpers.GetHashCode(target);
        public bool Fits(Ref target) => target.GetType() == type;
        public int Count(Ref target) => Many ? ((IList)target).Count : 1;
        /// An object, or a copy of an element.
        public Ref At(Ref target, int index) => Many ? ((IList)target)[index] : target;

        public void Write(Ref target, int index, Member member, Sample value)
        {
            var changed = member.Write(At(target, index), value);
            // An element is a copy, unless it is an object.
            if (Many) ((Array)(items == null ? target : items.GetValue(target))).SetValue(changed, index);
        }

        // --- Static fields ---

        private bool started;

        /// Null until the game uses the class. Reading a field earlier would start it.
        public Ref Statics
        {
            get
            {
                started = started || type.TypeInitializer == null || MonoStatics.Used(type);
                return started ? type : null;
            }
        }

        private static Task<List<Layout>> statics;

        /// Yields null while it works. Loading all classes of a game takes a moment, so
        /// it happens beside the game.
        public static IEnumerable<Layout> OfStatics()
        {
            statics = statics ?? Task.Run(FindStatics);
            while (!statics.IsCompleted) yield return null;
            if (statics.IsFaulted) yield break;
            foreach (var layout in statics.Result) yield return layout;
        }

        private static List<Layout> FindStatics()
        {
            var found = new List<Layout>();
            var known = new HashSet<Type>();
            foreach (var assembly in AppDomain.CurrentDomain.GetAssemblies())
            {
                Type[] types;
                try
                {
                    if (assembly.IsDynamic || IsLibrary(assembly.GetName().Name)) continue;
                    types = assembly.GetTypes();
                }
                catch (ReflectionTypeLoadException e) { types = e.Types; }
                catch (Exception) { continue; }
                foreach (var type in types)
                {
                    try { AddStatics(type, found, known); }
                    catch (Exception) { /* A library which it needs is missing. */ }
                }
            }
            return found;
        }

        private static void AddStatics(Type type, List<Layout> found, HashSet<Type> known)
        {
            if (type == null || type.IsGenericTypeDefinition || type.IsEnum) return;
            string name = NameOf(type);
            if (IsEngine(name) || IsLibrary(name)) return;
            for (var t = type; t != null; t = t.BaseType)
            {
                if (IsEngine(NameOf(t))) break;
                // Such as Singleton<Player>, which only exists as the parent of a class.
                if (t != type && !t.IsGenericType || !known.Add(t)) continue;
                var layout = new Layout { type = t, Name = name };
                layout.Add(t, "", None, true, false, false, false);
                if (!layout.Empty) found.Add(layout);
            }
        }
    }

    // Asks the Mono runtime whether the game has started a class, without doing it.
    internal static class MonoStatics
    {
        private const string Windows = "mono-2.0-bdwgc", Linux = "monobdwgc-2.0";

        [DllImport(Windows, EntryPoint = "mono_domain_get")] private static extern IntPtr DomainWindows();
        [DllImport(Windows, EntryPoint = "mono_class_from_mono_type")] private static extern IntPtr ClassWindows(IntPtr type);
        [DllImport(Windows, EntryPoint = "mono_class_vtable")] private static extern IntPtr TableWindows(IntPtr domain, IntPtr type);
        [DllImport(Windows, EntryPoint = "mono_vtable_get_static_field_data")] private static extern IntPtr DataWindows(IntPtr table);
        [DllImport(Windows, EntryPoint = "mono_field_get_offset")] private static extern uint OffsetWindows(IntPtr field);
        [DllImport(Linux, EntryPoint = "mono_domain_get")] private static extern IntPtr DomainLinux();
        [DllImport(Linux, EntryPoint = "mono_class_from_mono_type")] private static extern IntPtr ClassLinux(IntPtr type);
        [DllImport(Linux, EntryPoint = "mono_class_vtable")] private static extern IntPtr TableLinux(IntPtr domain, IntPtr type);
        [DllImport(Linux, EntryPoint = "mono_vtable_get_static_field_data")] private static extern IntPtr DataLinux(IntPtr table);
        [DllImport(Linux, EntryPoint = "mono_field_get_offset")] private static extern uint OffsetLinux(IntPtr field);

        private static readonly bool OnWindows = System.IO.Path.DirectorySeparatorChar == '\\';
        private static bool missing;

        /// Whether any of its fields has a value already.
        public static bool Used(Type type)
        {
            if (missing) return false;
            try
            {
                var handle = type.TypeHandle.Value;
                // Creating the table reserves the fields, but runs no code of the game.
                var data = OnWindows ? DataWindows(TableWindows(DomainWindows(), ClassWindows(handle))) : DataLinux(TableLinux(DomainLinux(), ClassLinux(handle)));
                if (data == IntPtr.Zero) return false;
                foreach (var field in type.GetFields(BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly))
                {
                    if (field.IsLiteral || field.IsDefined(typeof(ThreadStaticAttribute), false)) continue;
                    uint offset = OnWindows ? OffsetWindows(field.FieldHandle.Value) : OffsetLinux(field.FieldHandle.Value);
                    var of = field.FieldType;
                    int size = !of.IsValueType ? IntPtr.Size : of == typeof(bool) || of == typeof(byte) || of == typeof(sbyte) ? 1
                        : of == typeof(short) || of == typeof(ushort) || of == typeof(char) ? 2 : of == typeof(long) || of == typeof(ulong) || of == typeof(double) ? 8
                        : of == typeof(int) || of == typeof(uint) || of == typeof(float) ? 4 : 0;
                    for (int i = 0; i < size; i++)
                        if (Marshal.ReadByte(data, unchecked((int)offset) + i) != 0) return true;
                }
            }
            catch (Exception) { missing = true; }
            return false;
        }
    }
#endif

    /// Where names begin: an active MonoBehaviour, or a class with static fields.
    internal sealed class Root
    {
        public readonly MonoBehaviour Target;
        public readonly Layout Layout;
        public readonly string Owner;
        public readonly int Instance;

        public Root(Layout statics) { Layout = statics; Owner = "static"; }
        public Root(MonoBehaviour target, Layout layout, string owner, int instance)
        {
            Target = target; Layout = layout; Owner = owner; Instance = instance;
        }

        public Ref Object()
        {
            if (Target is null) return Layout.Statics;
#if NET6_0
            return IsAlive(Target) ? Target.Pointer : IntPtr.Zero;
#else
            return IsAlive(Target) ? Target : null;
#endif
        }

        // Neither collected by the garbage collector nor destroyed by Unity.
        public static bool IsAlive(MonoBehaviour target)
        {
            try
            {
#if NET6_0
                if (target is null || target.WasCollected || target.Pointer == IntPtr.Zero) return false;
#endif
                return target;
            }
            catch (Exception) { return false; }
        }
    }

    // An object and the way to it from a root. The game may drop or replace it in any
    // frame, so it is looked up each time and has to be the one from before.
    internal sealed class Holder
    {
        public readonly Root Root;
        public readonly Layout Layout;
        public readonly int Depth;
        private readonly Holder parent;
        private readonly Member link;
        private readonly long identity;
        private int index;

        public Holder(Root root) { Root = root; Layout = root.Layout; }
        public Holder(Holder parent, Member link, int index, Layout layout, Ref target)
        {
            this.parent = parent; this.link = link; this.index = index;
            Root = parent.Root; Layout = layout; Depth = parent.Depth + 1;
            identity = Layout.Identity(target);
        }

        // Values next to each other share the way. Only valid while the game waits.
        private static readonly Dictionary<Holder, Ref> Memo = new Dictionary<Holder, Ref>();
        public static void Forget() => Memo.Clear();

        private static bool Gone(Ref target) => target == default(Ref);
        private bool Same(Ref target) => !Gone(target) && Layout.Identity(target) == identity && Layout.Fits(target);

        /// The object, or null if it is gone.
        public Ref Object()
        {
            if (Memo.TryGetValue(this, out var now)) return now;
            return Memo[this] = Find();
        }

        private Ref Find()
        {
            if (parent == null) return Root.Object();
            var from = parent.Object();
            if (Gone(from)) return default(Ref);
            int count = parent.Layout.Count(from);
            // It has moved if the list lost or got others before it.
            for (int away = 0; away <= 64; away++)
                for (int side = -1; side <= 1; side += 2)
                {
                    int i = index + side * away;
                    if (i < 0 || i >= count || away == 0 && side > 0) continue;
                    var now = link.Follow(parent.Layout.At(from, i));
                    if (!Same(now)) continue;
                    index = i;
                    return Layout.Loaded(now) ? now : default(Ref);
                }
            return default(Ref);
        }

        private string Prefix => parent == null ? "" : parent.NameOf(index, link);

        /// Such as inventory.items[3].count
        public string NameOf(int element, Member member)
        {
            string name = Prefix;
            if (Layout.Many) name += "[" + element.ToString(CultureInfo.InvariantCulture) + "]";
            return name == "" ? member.Name : member.Name == "" ? name : name + "." + member.Name;
        }

        /// What it refers to, if that is worth reading. "seen" is asked about new ones.
        public Holder Follow(Member member, int element, Ref at, Seen seen)
        {
            var target = member.Follow(at);
            if (Gone(target)) return null;
            var layout = Layout.Of(target);
            return layout.Empty || layout.Component || seen != null && !seen.Add(target) || !layout.Loaded(target) ? null : new Holder(this, member, element, layout, target);
        }
    }

    /// Objects that a scan has visited. Many small sets, as making one large set grow
    /// would stop the game for a moment.
    internal sealed class Seen
    {
#if NET6_0
        private readonly HashSet<IntPtr>[] sets = new HashSet<IntPtr>[256];
        private static HashSet<IntPtr> Create() => new HashSet<IntPtr>();
#else
        private sealed class ByIdentity : IEqualityComparer<object>
        {
            bool IEqualityComparer<object>.Equals(object a, object b) => ReferenceEquals(a, b);
            int IEqualityComparer<object>.GetHashCode(object item) => RuntimeHelpers.GetHashCode(item);
        }
        private static readonly ByIdentity Comparer = new ByIdentity();
        private readonly HashSet<object>[] sets = new HashSet<object>[256];
        private static HashSet<object> Create() => new HashSet<object>(Comparer);
#endif
        public int Count { get; private set; }

        public bool Add(Ref target)
        {
            long key = Layout.Identity(target) >> 4;
            int i = (int)((key ^ key >> 8) & 255);
            if (!(sets[i] = sets[i] ?? Create()).Add(target)) return false;
            Count++;
            return true;
        }
    }

    /// One value in the game.
    internal sealed class Slot
    {
        /// Longer texts are content of the game.
        public const int MaxText = 1024;

        private readonly Holder holder;
        public readonly Member Member;
        private readonly int index;
        private string id;
        /// Of a search result: the value at the last scan.
        public Sample Last;

        public Slot(Holder holder, Member member, int index) { this.holder = holder; Member = member; this.index = index; }

        public Root Root => holder.Root;
        public string Name => holder.NameOf(index, Member);
        public string Kind => ScanGoal.NameOf(Member.Kind);
        public string Id => id ?? (id = Root.Instance + ":" + Root.Layout.Name + ":" + Member.Declaring + ":" + Name);

        public bool Alive
        {
            get
            {
                try { var target = holder.Object(); return target != default(Ref) && index < holder.Layout.Count(target); }
                catch (Exception) { return false; }
            }
        }

        /// False if there is no value: the object is gone, or a text is missing.
        public static bool Read(Holder holder, Member member, int index, out Sample value)
        {
            value = default;
            try
            {
                var target = holder.Object();
                return target != default(Ref) && index < holder.Layout.Count(target) && member.Read(holder.Layout.At(target, index), out value);
            }
            catch (Exception) { return false; }
        }
        public bool Read(out Sample value) => Read(holder, Member, index, out value);

        public void Write(Sample value)
        {
            var target = holder.Object();
            if (target == default(Ref) || index >= holder.Layout.Count(target)) throw new ArgumentException("This value disappeared. Scan again.");
            holder.Layout.Write(target, index, Member, value);
        }

        // --- By name ---

        private static bool Begins(string name, string part, out string rest)
        {
            const string hidden = ">k__BackingField";
            rest = null;
            // A property without code of its own keeps its value in a hidden field.
            string plain = part.StartsWith("<", StringComparison.Ordinal) && part.EndsWith(hidden, StringComparison.Ordinal)
                ? part.Substring(1, part.Length - hidden.Length - 1) : part;
            foreach (var way in new[] { part, plain })
            {
                if (!name.StartsWith(way, StringComparison.OrdinalIgnoreCase)) continue;
                rest = name.Substring(way.Length);
                if (way == "" || rest == "" || rest[0] == '[') return true;
                if (rest[0] == '.') { rest = rest.Substring(1); return true; }
            }
            return false;
        }

        /// The value with this name. "first" is the class which declares its first part.
        public static Slot Find(Holder holder, string name, out string first)
        {
            first = null;
            var target = holder.Object();
            if (target == default(Ref) || holder.Depth > 12) return null;
            int index = 0;
            if (holder.Layout.Many)
            {
                int end = name.IndexOf(']');
                if (name == "" || name[0] != '[' || end < 0 || !int.TryParse(name.Substring(1, end - 1), NumberStyles.None, CultureInfo.InvariantCulture, out index)
                    || index >= holder.Layout.Count(target)) return null;
                name = name.Substring(end + 1);
                if (name.StartsWith(".", StringComparison.Ordinal)) name = name.Substring(1);
            }
            foreach (var member in holder.Layout.Values)
                if (Begins(name, member.Name, out var rest) && rest == "") { first = member.Declaring; return new Slot(holder, member, index); }
            foreach (var link in holder.Layout.Links)
            {
                if (!Begins(name, link.Name, out var rest) || rest == "") continue;
                var inner = holder.Follow(link, index, holder.Layout.At(target, index), null);
                var found = inner == null ? null : Find(inner, rest, out _);
                if (found != null) { first = link.Declaring; return found; }
            }
            return null;
        }
    }
}
