// The catalog of pipelines (docs/stream.md) for Apple silicon. Every pixel is whole-number arithmetic on
// the bytes of a texture, a color, and the target. The target is read where it lies, in the tile, so
// draws blend in the order in which they come.
#include <metal_stdlib>
using namespace metal;
#pragma METAL fp contract(off)

// One rectangle. `Instance` in gpu.rs has the same layout.
struct Draw {
    ushort4 rect;
    uint color;
    uint table;
    uint4 p;
    uint4 q;
};

struct Quad {
    float4 position [[position]];
    uint color [[flat]];
    uint table [[flat]];
    uint4 p [[flat]];
    uint4 q [[flat]];
};

vertex Quad quad_corner(uint corner [[vertex_id]], uint index [[instance_id]],
                        const device Draw* draws [[buffer(0)]], constant float2& size [[buffer(1)]]) {
    const device Draw& d = draws[index];
    float2 at = float2(corner & 1 ? d.rect.z : d.rect.x, corner & 2 ? d.rect.w : d.rect.y);
    Quad out;
    out.position = float4(at.x / size.x * 2 - 1, 1 - at.y / size.y * 2, 0, 1);
    out.color = d.color;
    out.table = d.table;
    out.p = d.p;
    out.q = d.q;
    return out;
}

using Texture = texture2d<float, access::read>;

// Whether clips hold, which is known when a pipeline is made.
constant bool clipping [[function_constant(0)]];
#define CLIPS , constant uint* clips [[buffer(2), function_constant(clipping)]]
#define UNDER_CLIPS , float4 under [[color(0), function_constant(clipping)]] CLIPS
#define FINISH(value) { float4 made = value; return clipping ? clipped(clips, in.position.xy, made, under) : made; }

// Channels in the order red, green, blue, and alpha.
static uint4 bytes(float4 v) { return uint4(rint(v * 255.0f)); }
static float4 unit(uint4 v) { return float4(v) / 255.0f; }
static uint4 split(uint color) { return uint4(color >> 16, color >> 8, color, color >> 24) & 255; }
static uint4 div255(uint4 x) { x += 128; return (x + (x >> 8)) >> 8; }
static uint4 mixed(uint4 color, uint4 coverage, uint4 under) {
    return uint4(div255(coverage * color + (255 - coverage) * under).rgb, 255);
}
// The texel for a pixel of a rectangle whose corner (p.x, p.y) shows texel (p.z, p.w).
static uint2 texel(uint2 at, uint4 p) { return at - p.xy + p.zw; }

// ---- shapes of PAINT and CLIP. libgfx-ref's paint.rs has the same numbers in the same order.

static float number(constant uint* words, uint at) { return as_type<float>(words[at]); }
static uint div255(uint x) { x += 128; return (x + (x >> 8)) >> 8; }
static float2 place(constant uint* words, uint at, float2 p) {
    return float2(number(words, at) * p.x + number(words, at + 1) * p.y + number(words, at + 2),
        number(words, at + 3) * p.x + number(words, at + 4) * p.y + number(words, at + 5));
}
static float unit_of(float x) { return min(max(x, 0.0f), 1.0f); }

static float boxed(constant uint* words, uint at, float2 scale, float2 p) {
    float4 b = float4(number(words, at), number(words, at + 1), number(words, at + 2), number(words, at + 3));
    float2 along = clamp((p - b.xy) * scale + 0.5f, 0.0f, 1.0f) + clamp((b.zw - p) * scale + 0.5f, 0.0f, 1.0f) - 1.0f;
    along = max(along, 0.0f);
    float cover = along.x * along.y;
    for (uint corner = 0; corner < 4; corner++) {
        float2 r = float2(number(words, at + 4 + 2 * corner), number(words, at + 5 + 2 * corner));
        float2 d = float2(corner == 0 || corner == 3 ? b.x + r.x - p.x : p.x - (b.z - r.x),
            corner < 2 ? b.y + r.y - p.y : p.y - (b.w - r.y));
        if (d.x > 0 && d.y > 0 && r.x > 0 && r.y > 0) {
            float2 q = d / r;
            float k = sqrt(q.x * q.x + q.y * q.y);
            float2 g = q / (r * scale);
            cover = min(cover, unit_of((1.0f - k) * k / sqrt(g.x * g.x + g.y * g.y) + 0.5f));
        }
    }
    return cover;
}

static uint coverage_of(constant uint* words, bool hole, float2 at) {
    float2 p = place(words, 0, at);
    float2 scale = float2(number(words, 18), number(words, 19));
    float cover = boxed(words, 6, scale, p);
    if (hole) cover *= 1.0f - boxed(words, 20, scale, p);
    return uint(cover * 255.0f + 0.5f);
}

static float4 clipped(constant uint* clips, float2 at, float4 made, float4 under) {
    uint k = 255;
    for (uint i = 0; i < clips[0]; i++) k = div255(k * coverage_of(clips + 1 + 20 * i, false, at));
    return unit(div255(k * bytes(made) + (255 - k) * bytes(under)));
}

fragment float4 solid(Quad in [[stage_in]] UNDER_CLIPS) { FINISH(unit(split(in.color))) }

fragment float4 copy(Quad in [[stage_in]], Texture source [[texture(0)]] UNDER_CLIPS) {
    uint4 s = bytes(source.read(uint2(in.position.xy) + in.p.xy));
    if (in.p.z) s.a = 255;
    FINISH(unit(s))
}

fragment float4 copy_scaled(Quad in [[stage_in]], Texture source [[texture(0)]] UNDER_CLIPS) {
    long2 from = long2(uint2(in.position.xy)) - long2(int2(in.p.xy));
    long n = in.q.x;
    // Rounded down, also left of and above the origin.
    long2 cell = select(from, from - (n - 1), from < 0) / n;
    uint4 s = bytes(source.read(uint2(cell) + in.p.zw));
    if (in.color & 1) s.a = 255;
    FINISH(unit(s))
}

fragment float4 nearest_scaled(Quad in [[stage_in]], Texture source [[texture(0)]] UNDER_CLIPS) {
    uint2 at = uint2(in.position.xy) - in.p.xy;
    FINISH(unit(bytes(source.read(at * in.q.zw / in.p.zw + in.q.xy))))
}

fragment float4 box_filter(Quad in [[stage_in]], Texture source [[texture(0)]] UNDER_CLIPS) {
    uint2 at = uint2(in.position.xy) - in.p.xy;
    uint2 from = at * in.q.zw / in.p.zw, to = (at + 1) * in.q.zw / in.p.zw;
    uint4 sum = 0;
    for (uint y = from.y; y < to.y; y++) {
        // Eight reads at a time, which the device does side by side: a pixel can be a million of them.
        uint x = from.x;
        for (; x + 8 <= to.x; x += 8) {
            uint2 row = uint2(x, y) + in.q.xy;
            float4 eight = source.read(row) + source.read(row + uint2(1, 0)) + source.read(row + uint2(2, 0)) + source.read(row + uint2(3, 0))
                + source.read(row + uint2(4, 0)) + source.read(row + uint2(5, 0)) + source.read(row + uint2(6, 0)) + source.read(row + uint2(7, 0));
            sum += bytes(eight);
        }
        for (; x < to.x; x++) sum += bytes(source.read(uint2(x, y) + in.q.xy));
    }
    uint count = (to.x - from.x) * (to.y - from.y);
    FINISH(unit(uint4(((sum + count / 2) / count).rgb, 255)))
}

static float4 over_under(uint4 s, uint4 under, uint flags) {
    uint4 out = min(s + div255(under * (255 - s.a)), 255);
    if (flags & 2) out.a = 255;
    return unit(out);
}

fragment float4 over(Quad in [[stage_in]], float4 under [[color(0)]], Texture source [[texture(0)]] CLIPS) {
    uint4 s = bytes(source.read(texel(uint2(in.position.xy), in.p)));
    if (in.color & 1) s.a = 255;
    FINISH(over_under(s, bytes(under), in.color))
}

fragment float4 over_straight(Quad in [[stage_in]], float4 under [[color(0)]], Texture source [[texture(0)]] CLIPS) {
    uint4 s = bytes(source.read(texel(uint2(in.position.xy), in.p)));
    s.rgb = div255(s * s.a).rgb;
    FINISH(over_under(s, bytes(under), in.color))
}

fragment float4 coverage(Quad in [[stage_in]], float4 under [[color(0)]], Texture source [[texture(0)]] CLIPS) {
    uint4 f = bytes(source.read(texel(uint2(in.position.xy), in.p)));
    FINISH(unit(mixed(split(in.color), in.q.x ? f : f.rrrr, bytes(under))))
}

fragment float4 coverage_over(Quad in [[stage_in]], float4 under [[color(0)]], Texture source [[texture(0)]] CLIPS) {
    uint4 s = div255(split(in.color) * bytes(source.read(texel(uint2(in.position.xy), in.p))).r);
    FINISH(over_under(s, bytes(under), 0))
}

fragment float4 solid_over(Quad in [[stage_in]], float4 under [[color(0)]] CLIPS) {
    FINISH(over_under(split(in.color), bytes(under), 0))
}

fragment float4 bitmap_text(Quad in [[stage_in]], float4 under [[color(0)]], Texture table [[texture(0)]] CLIPS) {
    uint2 cell = (uint2(in.position.xy) - in.p.xy) / in.q.z;
    uint f;
    if (in.q.w) {
        f = bytes(table.read(in.p.zw + cell)).r;
    } else {
        uint row = bytes(table.read(in.p.zw + uint2(0, cell.y))).r;
        f = (row >> (in.q.x - 1 - cell.x) & 1) * 255;
    }
    FINISH(unit(mixed(split(in.color), f, bytes(under))))
}

// What the span from `left` to `right` covers of the pixel `x`.
static float covered(float left, float right, uint x, uint width) {
    if (right <= left) return 0;
    uint start = uint(left), end = max(min(uint(ceil(right)), width), start);
    if (x < start || x >= end) return 0;
    if (start + 1 == end) return right - left;
    if (x == start) return float(start + 1) - left;
    if (x == end - 1) return right - float(end - 1);
    return 1;
}

fragment float4 coverage_spans(Quad in [[stage_in]], float4 under [[color(0)]], const device uint* data [[buffer(0)]] CLIPS) {
    uint2 at = uint2(in.position.xy) - in.p.xy;
    const device uint* table = data + in.q.x / 4;
    const device uint* entries = table + 8 * in.p.w + 1;
    float width = float(in.p.z), sum = 0;
    for (uint sub = 0; sub < 8; sub++) {
        uint first = table[8 * at.y + sub], last = table[8 * at.y + sub + 1];
        int winding = 0;
        float start = 0;
        for (uint i = first; i < last; i++) {
            float x = as_type<float>(entries[2 * i]);
            int before = winding;
            winding += int(entries[2 * i + 1]);
            if (before == 0 && winding != 0) start = x;
            else if (before != 0 && winding == 0) sum += covered(max(start, 0.0f), min(x, width), at.x, in.p.z);
        }
        if (winding != 0) sum += covered(max(start, 0.0f), width, at.x, in.p.z);
    }
    float c = sum * 0.125f * 255.0f;
    uint f = c >= 255.0f ? 255 : c <= 0.0f ? 0 : uint(c);
    FINISH(unit(mixed(split(in.color), f, bytes(under))))
}

// The pixel of column `k` of a line that goes `minor` down in `major` columns is the one where twice
// k * minor - j * major lies in [-major, major). Products that pass 64 bits wrap, and their difference
// does not: a pixel of a target is near the line's box.
fragment float4 line(Quad in [[stage_in]] UNDER_CLIPS) {
    long2 from = long2(int2(in.p.xy)), to = long2(int2(in.p.zw)), at = long2(uint2(in.position.xy));
    long2 whole = to - from, part = at - from;
    if (whole.x < 0) { whole.x = -whole.x; part.x = -part.x; }
    if (whole.y < 0) { whole.y = -whole.y; part.y = -part.y; }
    if (whole.y > whole.x) { whole = whole.yx; part = part.yx; }
    if (part.x < 0 || part.y < 0 || part.x > whole.x || part.y > whole.y) discard_fragment();
    long off = long(ulong(part.x) * ulong(whole.y) - ulong(part.y) * ulong(whole.x));
    if (whole.x != 0 && (off < -(whole.x >> 1) || off >= (whole.x + 1) >> 1)) discard_fragment();
    FINISH(unit(split(in.color)))
}

fragment float4 circle_fill(Quad in [[stage_in]] UNDER_CLIPS) {
    long2 d = long2(uint2(in.position.xy)) - long2(int2(in.p.xy));
    long r = int(in.p.z);
    if (d.x * d.x + d.y * d.y > r * r) discard_fragment();
    FINISH(unit(split(in.color)))
}

fragment float4 circle_outline(Quad in [[stage_in]] UNDER_CLIPS) {
    long2 d = long2(uint2(in.position.xy)) - long2(int2(in.p.xy));
    d = select(d, -d, d < 0);
    if (d.y > d.x) d = d.yx;
    long r = int(in.p.z), rr = r * r, low = d.x * d.x - d.x + d.y * d.y;
    if (r == 0 ? d.x != 0 : low > rr || rr >= low + 2 * d.x) discard_fragment();
    FINISH(unit(split(in.color)))
}

fragment float4 rounded_rect(Quad in [[stage_in]] UNDER_CLIPS) {
    long2 size = long2(int2(in.p.zw)), at = long2(uint2(in.position.xy)) - long2(int2(in.p.xy));
    long r = min(long(int(in.q.x)), min(size.x / 2, size.y / 2));
    // The distance from the nearer side, on each axis.
    at = min(at, size - 1 - at);
    if (at.x < r && at.y < r) {
        long2 d = 2 * (r - at) - 1;
        if (d.x * d.x + d.y * d.y > 4 * r * r) discard_fragment();
    }
    FINISH(unit(split(in.color)))
}

fragment float4 gradient_v(Quad in [[stage_in]] UNDER_CLIPS) {
    uint i = uint(in.position.y) - in.p.x, last = in.p.y - 1;
    uint4 top = split(in.color), bottom = split(in.p.z);
    if (last == 0) FINISH(unit(top))
    if (last < 1 << 23) FINISH(unit((top * (last - i) + bottom * i + last / 2) / last))
    FINISH(unit(uint4((ulong4(top) * (last - i) + ulong4(bottom) * i + last / 2) / ulong(last))))
}

// Three edges, each as the numbers a, b, and c of a * x + b * y + c, which is at least 0 inside.
fragment float4 triangle(Quad in [[stage_in]], const device long* edges [[buffer(0)]] UNDER_CLIPS) {
    long2 at = long2(uint2(in.position.xy));
    const device long* e = edges + in.table;
    for (uint i = 0; i < 3; i++, e += 3)
        if (e[0] * at.x + e[1] * at.y + e[2] < 0) discard_fragment();
    FINISH(unit(split(in.color)))
}

// ---- PAINT. What is known when a pipeline is made: where the color comes from, whether it is blended in a mode
// other than the plain one, and whether the shape has a hole.
constant uint origin [[function_constant(1)]];
constant bool moded [[function_constant(2)]];
constant bool holed [[function_constant(3)]];
constant bool sampling = origin == 4 || origin == 6;

static float erf_of(float x) {
    float a = min(abs(x), 16.0f);
    float p = 1.0f + a * (0.278393f + a * (0.230389f + a * (0.000972f + a * 0.078108f)));
    p = p * p;
    float e = 1.0f - 1.0f / (p * p);
    return x < 0 ? -e : e;
}
static float between(float low, float high, float k) { return 0.5f * (erf_of(high * k) - erf_of(low * k)); }

static float shadow_at(constant uint* words, float2 p) {
    float w = number(words, 40), h = number(words, 41), r = number(words, 42), k = number(words, 43);
    if (r == 0) return between(p.x - w, p.x + w, k) * between(p.y - h, p.y + h, k);
    float reach = 2.25f / k;
    float top = min(max(p.y - reach, -h), h), bottom = min(max(p.y + reach, -h), h);
    float step = (bottom - top) / 16.0f;
    float sum = 0, last = erf_of((p.y - top) * k);
    for (uint i = 0; i < 16; i++) {
        float middle = top + (float(i) + 0.5f) * step;
        float next = erf_of((p.y - (top + float(i + 1) * step)) * k);
        float over = max(abs(middle) - (h - r), 0.0f);
        float half_width = w - r + sqrt(max(r * r - over * over, 0.0f));
        sum += 0.5f * (last - next) * between(p.x - half_width, p.x + half_width, k);
        last = next;
    }
    return unit_of(sum);
}

static uint4 gradient_at(uint flags, constant uint* words, float2 p) {
    float t;
    if (origin == 1) t = p.x;
    else if (origin == 2) t = sqrt(p.x * p.x + p.y * p.y);
    else {
        float a = abs(p.x), b = abs(p.y), far = max(a, b), near = min(a, b);
        float r = far == 0 ? 0 : near / far, q = r * r;
        t = r * (0.15915132f + q * (-0.052938566f + q * (0.030802904f + q * (-0.018529838f + q * (0.008379072f + q * -0.0018651521f)))));
        if (b > a) t = 0.25f - t;
        if (p.x < 0) t = 0.5f - t;
        if (p.y < 0) t = 1.0f - t;
    }
    if (flags & 1 << 7) t -= floor(t);
    uint count = words[45], i = 0;
    constant uint* stops = words + 46;
    while (i < count && t >= number(stops, 3 * i)) i++;
    if (i == 0) return split(stops[2]);
    if (i == count) return split(stops[3 * count - 1]);
    float4 from = float4(split(stops[3 * i - 1])), to = float4(split(stops[3 * i + 2]));
    float w = unit_of((t - number(stops, 3 * i - 3)) * number(stops, 3 * i + 1));
    return uint4(from + (to - from) * w + 0.5f);
}

// The two texels on an axis, and how much of the second in 256ths.
static uint3 on_axis(float at, uint low, uint high, bool repeat, bool nearest) {
    float size = float(high - low);
    at = at - float(low);
    if (!nearest) at -= 0.5f;
    if (repeat) at -= floor(at / size) * size;
    at = min(max(at, -1.0f), size);
    float whole = floor(at);
    uint part = nearest ? 0 : uint((at - whole) * 256.0f);
    int first = int(whole), last = int(high - low) - 1;
    if (repeat) {
        // Half a texel before the first is the last one, and so is what rounding leaves at the end.
        first = first < 0 ? last : min(first, last);
        return uint3(low + uint(first), low + (first == last ? 0 : uint(first) + 1), part);
    }
    return uint3(low + uint(clamp(first, 0, last)), low + uint(clamp(first + 1, 0, last)), part);
}

static uint4 picture_at(uint flags, constant uint* words, Texture source, float2 at) {
    uint n = words[44];
    uint4 sum = 0;
    bool repeat = flags & 1 << 7, nearest = flags & 1 << 8;
    for (uint j = 0; j < n; j++) for (uint i = 0; i < n; i++) {
        float2 off = (float2(float(i), float(j)) + 0.5f) / float(n) - 0.5f;
        float2 p = place(words, 32, at + off);
        uint3 x = on_axis(p.x, words[40], words[42], repeat, nearest), y = on_axis(p.y, words[41], words[43], repeat, nearest);
        if (nearest) { sum += 256 * bytes(source.read(uint2(x.x, y.x))); continue; }
        uint4 top = bytes(source.read(uint2(x.x, y.x))) * (256 - x.z) + bytes(source.read(uint2(x.y, y.x))) * x.z;
        uint4 bottom = bytes(source.read(uint2(x.x, y.y))) * (256 - x.z) + bytes(source.read(uint2(x.y, y.y))) * x.z;
        sum += (top * (256 - y.z) + bottom * y.z + 128) >> 8;
    }
    uint count = 256 * n * n;
    uint4 s = (sum + count / 2) / count;
    if (flags & 1 << 9) s.a = 255;
    if (flags & (1 << 10 | 1 << 11)) return div255(split(words[39]) * (flags & 1 << 10 ? s.r : s.a));
    return s;
}

static uint4 blur_at(uint flags, constant uint* words, Texture source, float2 at) {
    int2 p = int2(floor(place(words, 32, at))), low = int2(words[40], words[41]), high = int2(words[42], words[43]) - 1;
    int2 way = flags & 1 << 13 ? int2(0, 1) : int2(1, 0);
    uint4 sum = bytes(source.read(uint2(clamp(p, low, high)))) * words[46];
    for (int i = 1; i < int(words[45]); i++)
        sum += bytes(source.read(uint2(clamp(p - i * way, low, high))) + source.read(uint2(clamp(p + i * way, low, high)))) * words[46 + i];
    return (sum + 32768) >> 16;
}

static float lum(float3 c) { return 0.3f * c.r + 0.59f * c.g + 0.11f * c.b; }
static float3 with_lum(float3 c, float l) {
    c = c + (l - lum(c));
    l = lum(c);
    float low = min(min(c.r, c.g), c.b), high = max(max(c.r, c.g), c.b);
    if (low < 0) c = l + (c - l) * l / (l - low);
    if (high > 1) c = l + (c - l) * (1.0f - l) / (high - l);
    return c;
}
static float sat(float3 c) { return max(max(c.r, c.g), c.b) - min(min(c.r, c.g), c.b); }
static float3 with_sat(float3 c, float s) {
    float low = min(min(c.r, c.g), c.b), range = sat(c);
    return range > 0 ? (c - low) * s / range : float3(0);
}
static float hard(float b, float s) {
    if (s <= 0.5f) return b * (2.0f * s);
    float t = 2.0f * s - 1.0f;
    return b + t - b * t;
}
static float mixed_one(uint mode, float b, float s) {
    switch (mode) {
        case 1: return b * s;
        case 2: return b + s - b * s;
        case 3: return hard(s, b);
        case 4: return min(b, s);
        case 5: return max(b, s);
        case 6: return b == 0 ? 0 : s >= 1 ? 1 : min(b / (1.0f - s), 1.0f);
        case 7: return b >= 1 ? 1 : s == 0 ? 0 : 1.0f - min((1.0f - b) / s, 1.0f);
        case 8: return hard(b, s);
        case 9: {
            if (s <= 0.5f) return b - (1.0f - 2.0f * s) * b * (1.0f - b);
            float d = b <= 0.25f ? ((16.0f * b - 12.0f) * b + 4.0f) * b : sqrt(b);
            return b + (2.0f * s - 1.0f) * (d - b);
        }
        case 10: return abs(b - s);
        case 11: return b + s - 2.0f * b * s;
        default: return s;
    }
}
static float3 mixed_all(uint mode, float3 b, float3 s) {
    switch (mode) {
        case 12: return with_lum(with_sat(s, sat(b)), lum(b));
        case 13: return with_lum(with_sat(b, sat(s)), lum(b));
        case 14: return with_lum(s, lum(b));
        case 15: return with_lum(b, lum(s));
        default: return float3(mixed_one(mode, b.r, s.r), mixed_one(mode, b.g, s.g), mixed_one(mode, b.b, s.b));
    }
}

static uint4 blended(uint mode, uint4 s, uint4 d) {
    if (!moded) return min(s + div255(d * (255 - s.a)), 255);
    if (mode == 16) return min(s + d, 255);
    if (mode == 17) return div255(d * s.a);
    if (mode == 18) return div255(d * (255 - s.a));
    float4 sf = float4(s) / 255.0f, df = float4(d) / 255.0f;
    float3 both = mixed_all(mode, df.a > 0 ? min(df.rgb / df.a, 1.0f) : float3(0), sf.a > 0 ? min(sf.rgb / sf.a, 1.0f) : float3(0));
    float3 c = sf.rgb * (1.0f - df.a) + df.rgb * (1.0f - sf.a) + sf.a * df.a * both;
    float4 out = float4(c, sf.a + df.a - sf.a * df.a);
    return uint4(clamp(out, 0.0f, 1.0f) * 255.0f + 0.5f);
}

fragment float4 paint(Quad in [[stage_in]], float4 under [[color(0)]], Texture source [[texture(0), function_constant(sampling)]],
                      constant uint* words [[buffer(1)]] CLIPS) {
    float2 at = in.position.xy;
    uint flags = in.color;
    uint much = div255(coverage_of(words, holed, at) * words[38]);
    uint4 color;
    if (origin == 0) color = split(words[39]);
    else if (origin < 4) color = gradient_at(flags, words, place(words, 32, at));
    else if (origin == 4) color = picture_at(flags, words, source, at);
    else if (origin == 5) {
        float f = shadow_at(words, place(words, 32, at));
        if (flags & 1 << 12) f = 1.0f - f;
        color = div255(split(words[39]) * uint(unit_of(f) * 255.0f + 0.5f));
    } else color = blur_at(flags, words, source, at);
    uint4 out = blended(flags & 31, div255(color * much), bytes(under));
    if (flags & 1 << 6) out.a = 255;
    FINISH(unit(out))
}
