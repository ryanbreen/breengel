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

fragment float4 solid(Quad in [[stage_in]]) { return unit(split(in.color)); }

fragment float4 copy(Quad in [[stage_in]], Texture source [[texture(0)]]) {
    uint4 s = bytes(source.read(uint2(in.position.xy) + in.p.xy));
    if (in.p.z) s.a = 255;
    return unit(s);
}

fragment float4 copy_scaled(Quad in [[stage_in]], Texture source [[texture(0)]]) {
    long2 from = long2(uint2(in.position.xy)) - long2(int2(in.p.xy));
    long n = in.q.x;
    // Rounded down, also left of and above the origin.
    long2 cell = select(from, from - (n - 1), from < 0) / n;
    uint4 s = bytes(source.read(uint2(cell) + in.p.zw));
    if (in.color & 1) s.a = 255;
    return unit(s);
}

fragment float4 nearest_scaled(Quad in [[stage_in]], Texture source [[texture(0)]]) {
    uint2 at = uint2(in.position.xy) - in.p.xy;
    return unit(bytes(source.read(at * in.q.zw / in.p.zw + in.q.xy)));
}

fragment float4 box_filter(Quad in [[stage_in]], Texture source [[texture(0)]]) {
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
    return unit(uint4(((sum + count / 2) / count).rgb, 255));
}

static float4 over_under(uint4 s, uint4 under, uint flags) {
    uint4 out = s + div255(under * (255 - s.a));
    if (flags & 2) out.a = 255;
    return unit(out);
}

fragment float4 over(Quad in [[stage_in]], float4 under [[color(0)]], Texture source [[texture(0)]]) {
    uint4 s = bytes(source.read(texel(uint2(in.position.xy), in.p)));
    if (in.color & 1) s.a = 255;
    return over_under(s, bytes(under), in.color);
}

fragment float4 over_straight(Quad in [[stage_in]], float4 under [[color(0)]], Texture source [[texture(0)]]) {
    uint4 s = bytes(source.read(texel(uint2(in.position.xy), in.p)));
    s.rgb = div255(s * s.a).rgb;
    return over_under(s, bytes(under), in.color);
}

fragment float4 coverage(Quad in [[stage_in]], float4 under [[color(0)]], Texture source [[texture(0)]]) {
    uint4 f = bytes(source.read(texel(uint2(in.position.xy), in.p)));
    return unit(mixed(split(in.color), in.q.x ? f : f.rrrr, bytes(under)));
}

fragment float4 bitmap_text(Quad in [[stage_in]], float4 under [[color(0)]], Texture table [[texture(0)]]) {
    uint2 cell = (uint2(in.position.xy) - in.p.xy) / in.q.z;
    uint f;
    if (in.q.w) {
        f = bytes(table.read(in.p.zw + cell)).r;
    } else {
        uint row = bytes(table.read(in.p.zw + uint2(0, cell.y))).r;
        f = (row >> (in.q.x - 1 - cell.x) & 1) * 255;
    }
    return unit(mixed(split(in.color), f, bytes(under)));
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

fragment float4 coverage_spans(Quad in [[stage_in]], float4 under [[color(0)]], const device uint* data [[buffer(0)]]) {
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
    return unit(mixed(split(in.color), f, bytes(under)));
}

// The pixel of column `k` of a line that goes `minor` down in `major` columns is the one where twice
// k * minor - j * major lies in [-major, major). Products that pass 64 bits wrap, and their difference
// does not: a pixel of a target is near the line's box.
fragment float4 line(Quad in [[stage_in]]) {
    long2 from = long2(int2(in.p.xy)), to = long2(int2(in.p.zw)), at = long2(uint2(in.position.xy));
    long2 whole = to - from, part = at - from;
    if (whole.x < 0) { whole.x = -whole.x; part.x = -part.x; }
    if (whole.y < 0) { whole.y = -whole.y; part.y = -part.y; }
    if (whole.y > whole.x) { whole = whole.yx; part = part.yx; }
    if (part.x < 0 || part.y < 0 || part.x > whole.x || part.y > whole.y) discard_fragment();
    long off = long(ulong(part.x) * ulong(whole.y) - ulong(part.y) * ulong(whole.x));
    if (whole.x != 0 && (off < -(whole.x >> 1) || off >= (whole.x + 1) >> 1)) discard_fragment();
    return unit(split(in.color));
}

fragment float4 circle_fill(Quad in [[stage_in]]) {
    long2 d = long2(uint2(in.position.xy)) - long2(int2(in.p.xy));
    long r = int(in.p.z);
    if (d.x * d.x + d.y * d.y > r * r) discard_fragment();
    return unit(split(in.color));
}

fragment float4 circle_outline(Quad in [[stage_in]]) {
    long2 d = long2(uint2(in.position.xy)) - long2(int2(in.p.xy));
    d = select(d, -d, d < 0);
    if (d.y > d.x) d = d.yx;
    long r = int(in.p.z), rr = r * r, low = d.x * d.x - d.x + d.y * d.y;
    if (r == 0 ? d.x != 0 : low > rr || rr >= low + 2 * d.x) discard_fragment();
    return unit(split(in.color));
}

fragment float4 rounded_rect(Quad in [[stage_in]]) {
    long2 size = long2(int2(in.p.zw)), at = long2(uint2(in.position.xy)) - long2(int2(in.p.xy));
    long r = min(long(int(in.q.x)), min(size.x / 2, size.y / 2));
    // The distance from the nearer side, on each axis.
    at = min(at, size - 1 - at);
    if (at.x < r && at.y < r) {
        long2 d = 2 * (r - at) - 1;
        if (d.x * d.x + d.y * d.y > 4 * r * r) discard_fragment();
    }
    return unit(split(in.color));
}

fragment float4 gradient_v(Quad in [[stage_in]]) {
    uint i = uint(in.position.y) - in.p.x, last = in.p.y - 1;
    uint4 top = split(in.color), bottom = split(in.p.z);
    if (last == 0) return unit(top);
    if (last < 1 << 23) return unit((top * (last - i) + bottom * i + last / 2) / last);
    return unit(uint4((ulong4(top) * (last - i) + ulong4(bottom) * i + last / 2) / ulong(last)));
}

// Three edges, each as the numbers a, b, and c of a * x + b * y + c, which is at least 0 inside.
fragment float4 triangle(Quad in [[stage_in]], const device long* edges [[buffer(0)]]) {
    long2 at = long2(uint2(in.position.xy));
    const device long* e = edges + in.table;
    for (uint i = 0; i < 3; i++, e += 3)
        if (e[0] * at.x + e[1] * at.y + e[2] < 0) discard_fragment();
    return unit(split(in.color));
}
