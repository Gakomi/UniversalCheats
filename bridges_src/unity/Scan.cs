// What a scan keeps. The same rules as in src/scan.rs of the trainer, and tested
// with the same lines: tests/scan_rules.txt.
using System;
using System.Collections.Generic;
using System.Globalization;

namespace UniversalCheats
{
    internal enum Kind { Bool, SByte, Byte, Short, UShort, Int, UInt, Long, ULong, Float, Double, Enum, String }

    /// A value at one moment. Decimal numbers are stored as the bits of a double.
    internal struct Sample
    {
        public long Whole;
        public string Text;

        public double Real => BitConverter.Int64BitsToDouble(Whole);
        public static Sample Of(long value) => new Sample { Whole = value };
        public static Sample Of(double value) => new Sample { Whole = BitConverter.DoubleToInt64Bits(value) };
        public static Sample Of(string value) => new Sample { Text = value };
        public bool Same(Sample other) => Whole == other.Whole && Text == other.Text;
    }

    internal sealed class ScanGoal
    {
        private enum Mode { Exact, Greater, Less, Unknown, Changed, Unchanged, Increased, Decreased, IncreasedBy, DecreasedBy }
        private enum Want { Nothing, Flag, Text, Number }

        private static readonly CultureInfo Inv = CultureInfo.InvariantCulture;
        private static readonly int KindCount = Enum.GetValues(typeof(Kind)).Length;
        private readonly Mode mode;
        private readonly Want want;
        private readonly string text;
        private readonly bool flag;
        private readonly long? whole;
        private readonly double real, unit = 1;
        private readonly double? tolerance;
        private readonly bool[] covers = new bool[KindCount];

        // Unsigned numbers of 64 bits are sent as Long.
        public static string NameOf(Kind kind) => kind == Kind.ULong ? "Long" : kind.ToString();
        public static bool IsReal(Kind kind) => kind == Kind.Float || kind == Kind.Double;
        private static bool IsWhole(Kind kind) => kind >= Kind.SByte && kind <= Kind.ULong;

        public ScanGoal(Command request)
        {
            if (!Enum.TryParse((request.mode ?? "").Replace("_", ""), true, out mode)) throw new ArgumentException("Invalid command");
            bool first = request.step == "first", numeric = mode == Mode.Greater || mode == Mode.Less || mode >= Mode.IncreasedBy;
            string types = request.kind ?? "", entered = (request.value ?? "").Trim();
            if (first && mode > Mode.Unknown) throw new ArgumentException("This needs an earlier scan to compare with.");
            bool texts = types == "Text" || types == "String" || types == "Name";
            if (numeric && (texts || types == "Bool" || types == "Enum")) throw new ArgumentException("Only numbers can be compared like this.");
            if (mode == Mode.Exact || numeric)
            {
                bool isFlag = bool.TryParse(entered, out flag);
                if (texts) { want = Want.Text; text = request.value; }
                else if (types == "Bool")
                {
                    want = Want.Flag;
                    if (!isFlag && entered != "0" && entered != "1") throw new ArgumentException("Enter true or false.");
                    flag |= entered == "1";
                }
                else if (Number(entered, out real, out whole, out unit)) want = Want.Number;
                else if (numeric || entered == "" || types != "" && types != "Enum") throw new ArgumentException("Enter a number.");
                else if (isFlag && types == "") want = Want.Flag;
                else { want = Want.Text; text = entered; }
            }
            if (want == Want.Number && mode != Mode.Exact)
            {
                if (double.IsNaN(real) || double.IsInfinity(real)) throw new ArgumentException("Enter a number.");
                if (mode >= Mode.IncreasedBy && real <= 0) throw new ArgumentException("Enter a number above 0.");
            }
            string by = (request.tolerance ?? "").Trim();
            if (by != "")
            {
                if (!double.TryParse(by, NumberStyles.Float, Inv, out double number) || !(number >= 0) || double.IsInfinity(number))
                    throw new ArgumentException("The tolerance has to be a number of 0 or more.");
                tolerance = number;
            }
            for (int i = 0; i < covers.Length; i++)
            {
                var kind = (Kind)i;
                bool number = IsWhole(kind) || IsReal(kind);
                // A scan of everything would record all texts of the game.
                bool fits = types == "" ? kind != Kind.String || !first || want == Want.Text
                    : types == "Number" ? number : types == "Whole" ? IsWhole(kind) : types == "Decimal" ? IsReal(kind)
                    : types == "Text" ? kind == Kind.String : NameOf(kind) == types;
                covers[i] = fits && (want == Want.Nothing || want == Want.Flag && kind == Kind.Bool
                    || want == Want.Text && (kind == Kind.String || kind == Kind.Enum)
                    // The number of an enum is not on screen, so it has to be asked for.
                    || want == Want.Number && (number || kind == Kind.Enum && types == "Enum"));
            }
        }

        private static bool Number(string text, out double real, out long? whole, out double unit)
        {
            whole = null;
            unit = 1;
            string word = text.TrimStart('+', '-').ToLowerInvariant();
            real = word == "nan" ? double.NaN : text.StartsWith("-", StringComparison.Ordinal) ? double.NegativeInfinity : double.PositiveInfinity;
            if (word == "nan" || word == "inf" || word == "infinity") return true;
            // Other names of these numbers would be texts.
            if (word == "" || !char.IsDigit(word[0]) && word[0] != '.' || !double.TryParse(text, NumberStyles.Float, Inv, out real)) return false;
            int dot = text.IndexOf('.');
            if (dot >= 0) unit = Math.Pow(10, -Math.Min(text.Length - dot - 1, 15));
            if (long.TryParse(text, NumberStyles.AllowLeadingSign, Inv, out long exact)) whole = exact;
            else if (real == Math.Floor(real) && Math.Abs(real) < 9007199254740992) whole = (long)real;
            return true;
        }

        public bool Any => mode == Mode.Unknown;
        public bool Covers(Kind kind) => covers[(int)kind];

        private static bool Near(double a, double b, double by) => a == b || double.IsNaN(a) && double.IsNaN(b) || Math.Abs(a - b) <= by;

        /// "name" tells the name of an enum's number. Infinity is larger than every
        /// number. NaN equals only itself and is neither larger nor smaller.
        public bool Keeps(Kind kind, Sample now, Sample? before, Func<long, string> name)
        {
            if (!Covers(kind)) return false;
            bool decimals = IsReal(kind);
            if (mode <= Mode.Unknown)
            {
                if (want == Want.Nothing) return true;
                if (want == Want.Flag) return now.Whole != 0 == flag;
                if (want == Want.Text) return string.Equals(kind == Kind.Enum ? name(now.Whole) : now.Text, text, StringComparison.OrdinalIgnoreCase);
                if (decimals && mode == Mode.Exact)
                    // As the game would store it.
                    return Near(now.Real, kind == Kind.Float ? (float)real : real, tolerance ?? unit / 2);
                if (decimals) return mode == Mode.Greater ? now.Real > real : now.Real < real;
                if (mode == Mode.Exact) return now.Whole == whole;
                if (whole is long exact) return mode == Mode.Greater ? now.Whole > exact : now.Whole < exact;
                return mode == Mode.Greater ? now.Whole > real : now.Whole < real;
            }
            if (!(before is Sample last)) return false;
            if (mode == Mode.Changed || mode == Mode.Unchanged)
                return (decimals ? Near(now.Real, last.Real, tolerance ?? 0) : now.Same(last)) == (mode == Mode.Unchanged);
            if (kind == Kind.String) return false;
            // Turned around, a decrease is an increase.
            if (mode == Mode.Decreased || mode == Mode.DecreasedBy) { var other = now; now = last; last = other; }
            if (mode == Mode.Increased || mode == Mode.Decreased)
                return decimals ? now.Real > last.Real && now.Real - last.Real > (tolerance ?? 0) : now.Whole > last.Whole;
            if (!decimals) return now.Whole > last.Whole && now.Whole - last.Whole == whole;
            // Both ends were rounded on screen, so a whole digit may be missing.
            return now.Real > last.Real && Math.Abs(now.Real - last.Real - real) <= (tolerance ?? unit);
        }
    }

    /// The parts of names which a scan looks for.
    internal sealed class ScanNames
    {
        private readonly string owner, type, member;
        public ScanNames(Command request)
        {
            owner = (request.@object ?? "").Trim();
            type = (request.@class ?? "").Trim();
            member = (request.field ?? "").Trim();
        }
        public bool Any => owner == "" && type == "" && member == "";
        private static bool Fits(string name, string part) => part == "" || (name ?? "").IndexOf(part, StringComparison.OrdinalIgnoreCase) >= 0;
        public bool Object(string name, string typeName) => Fits(name, owner) && Fits(typeName, type);
        /// The name of a value is only made if it is needed.
        public bool Field(Func<string> name) => member == "" || Fits(name(), member);
        public bool AnyField => member == "";
    }

    /// A list that never copies all of its items to make room.
    internal sealed class Paged<T>
    {
        private const int Size = 4096;
        private readonly List<T[]> pages = new List<T[]>();
        public int Count { get; private set; }
        public T this[int i] => pages[i / Size][i % Size];

        public void Add(T item)
        {
            if (Count == pages.Count * Size) pages.Add(new T[Size]);
            pages[Count / Size][Count % Size] = item;
            Count++;
        }

        public void Truncate(int count)
        {
            int used = (count + Size - 1) / Size;
            if (used < pages.Count) pages.RemoveRange(used, pages.Count - used);
            Count = count;
        }
    }
}
