#!/usr/bin/env python3
"""Makes src/unicode.bin from the data files of the Unicode Character Database.

    python3 unicode.py FOLDER src/unicode.bin

FOLDER has the files of https://www.unicode.org/Public/17.0.0/ucd/ that are named below, and emoji-data.txt. The layout of what
is written is in src/unicode.rs.
"""
import struct
import sys

folder, out = sys.argv[1:]
COUNT = 0x110000
BLOCK = 128

GC = "Cn Lu Ll Lt Lm Lo Mn Mc Me Nd Nl No Pc Pd Ps Pe Pi Pf Po Sm Sc Sk So Zs Zl Zp Cc Cf Cs Co".split()
JOINING = "U C D L R T".split()
SYLLABIC = """Other Avagraha Bindu Brahmi_Joining_Number Cantillation_Mark Consonant Consonant_Dead Consonant_Final
Consonant_Head_Letter Consonant_Initial_Postfixed Consonant_Killer Consonant_Medial Consonant_Placeholder
Consonant_Preceding_Repha Consonant_Prefixed Consonant_Subjoined Consonant_Succeeding_Repha Consonant_With_Stacker
Gemination_Mark Invisible_Stacker Joiner Modifying_Letter Non_Joiner Nukta Number Number_Joiner Pure_Killer
Register_Shifter Reordering_Killer Syllable_Modifier Tone_Letter Tone_Mark Virama Visarga Vowel Vowel_Dependent
Vowel_Independent""".split()
POSITIONAL = """NA Right Left Visual_Order_Left Left_And_Right Top Bottom Top_And_Bottom Top_And_Bottom_And_Right
Top_And_Bottom_And_Left Top_And_Right Top_And_Left Top_And_Left_And_Right Bottom_And_Left Bottom_And_Right Overstruck""".split()
BIDI = "L R AL EN ES ET AN CS NSM BN B S WS ON LRE LRO RLE RLO PDF LRI RLI FSI PDI".split()
LONG = {"Left_To_Right": "L", "Right_To_Left": "R", "Arabic_Letter": "AL", "European_Terminator": "ET", "Boundary_Neutral": "BN"}


def lines(name):
    for line in open("%s/%s" % (folder, name), encoding="utf-8"):
        missing = line.startswith("# @missing:")
        line = (line[11:] if missing else line).split("#")[0].strip()
        if line:
            yield missing, [f.strip() for f in line.split(";")]


def span(text):
    ends = [int(p, 16) for p in text.split("..")]
    return range(ends[0], ends[-1] + 1)


def ranges(name, into, value, default=None):
    """Lines of a range and one property. Those that begin with @missing are defaults, and come first."""
    for wanted in (True, False):
        for missing, f in lines(name):
            if missing == wanted and len(f) >= 2 and (default or not missing):
                v = value(f)
                if v is not None:
                    for c in span(f[0]):
                        into[c] = v


gc, ccc = [0] * COUNT, [0] * COUNT
decompositions = {}
first = None
for _, f in lines("UnicodeData.txt"):
    c = int(f[0], 16)
    if f[1].endswith(", First>"):
        first = c
        continue
    for k in range(first if first is not None else c, c + 1):
        gc[k], ccc[k] = GC.index(f[2]), int(f[3])
    first = None
    if f[5] and not f[5].startswith("<"):
        decompositions[c] = [int(p, 16) for p in f[5].split()]

names = {}
for _, f in lines("PropertyValueAliases.txt"):
    if f[0] == "sc":
        names[f[2]] = f[1]
script_tags = ["Zyyy", "Zinh", "Zzzz"] + sorted(set(names.values()) - {"Zyyy", "Zinh", "Zzzz", "Qaai"})
scripts = [2] * COUNT
ranges("Scripts.txt", scripts, lambda f: script_tags.index(names[f[1]]))
joining = [0] * COUNT
ranges("DerivedJoiningType.txt", joining, lambda f: JOINING.index(f[1]))
syllabic, positional = [0] * COUNT, [0] * COUNT
ranges("IndicSyllabicCategory.txt", syllabic, lambda f: SYLLABIC.index(f[1]))
ranges("IndicPositionalCategory.txt", positional, lambda f: POSITIONAL.index(f[1]))
bidi = [0] * COUNT
ranges("DerivedBidiClass.txt", bidi, lambda f: BIDI.index(LONG.get(f[1], f[1])), default=True)
flags = [0] * COUNT
for name, wanted, bit in (("DerivedCoreProperties.txt", "Default_Ignorable_Code_Point", 1), ("emoji-data.txt", "Extended_Pictographic", 2),
                          ("emoji-data.txt", "Emoji_Presentation", 4), ("PropList.txt", "Variation_Selector", 8), ("emoji-data.txt", "Emoji_Modifier", 16)):
    for missing, f in lines(name):
        if not missing and len(f) == 2 and f[1] == wanted:
            for c in span(f[0]):
                flags[c] |= bit
excluded = set()
for missing, f in lines("DerivedNormalizationProps.txt"):
    if not missing and f[1] == "Full_Composition_Exclusion":
        excluded.update(span(f[0]))
mirrors = sorted((int(f[0], 16), int(f[1], 16)) for m, f in lines("BidiMirroring.txt") if not m)
brackets = sorted((int(f[0], 16), int(f[1], 16), 1 if f[2] == "o" else 2) for m, f in lines("BidiBrackets.txt") if not m and f[2] in "oc")

records, blocks, index = {}, {}, []
for at in range(0, COUNT, BLOCK):
    block = []
    for c in range(at, at + BLOCK):
        record = (scripts[c], gc[c], ccc[c], joining[c], syllabic[c], positional[c], bidi[c], flags[c])
        block.append(records.setdefault(record, len(records)))
    index.append(blocks.setdefault(tuple(block), len(blocks)))

pairs = sorted((d[0], d[1], c) for c, d in decompositions.items() if len(d) == 2 and c not in excluded)
singles = sorted((c, d[0], d[1] if len(d) > 1 else 0) for c, d in decompositions.items())
parts = [
    "".join(script_tags).encode("ascii"),
    b"".join(bytes(r) for r in records),
    struct.pack("<%dH" % len(index), *index),
    b"".join(struct.pack("<%dH" % BLOCK, *b) for b in blocks),
    b"".join(struct.pack("<III", *d) for d in singles),
    b"".join(struct.pack("<III", *d) for d in pairs),
    b"".join(struct.pack("<II", *d) for d in mirrors),
    b"".join(struct.pack("<III", *d) for d in brackets),
]
data = struct.pack("<8I", *[len(p) for p in parts]) + b"".join(parts)
open(out, "wb").write(data)
print("%d scripts, %d records, %d blocks, %d decompositions, %d pairs, %d bytes" % (len(script_tags), len(records), len(blocks), len(singles), len(pairs), len(data)))
