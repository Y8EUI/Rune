// Every picture the editor makes, for the preview and the saved file alike. Shader model 4: every Direct3D 11 card runs it.
// Written without loops over the constants and without a switch, so that the smallest compilers take it too.

Texture2D Tex : register(t0);    // the picture: BGRA, or a video's luma
Texture2D Uv : register(t1);     // a video's colour planes
Texture2D Other : register(t2);  // a second picture of the same frame (a soft copy, the trail, the part coming, what is under a layer)
SamplerState Lin : register(s0);

cbuffer Draw : register(b0)
{
    float4 Place0, Place1;   // the quad: its corners (0..1) to the screen
    float4 Tex0, Tex1;       // and to the picture's texture
    float4 Bounds;           // the part of the texture that may be read (left, top, right, bottom)
    float4 Size;             // the texture's size, and the frame's drawn on, in pixels
    float4 Kind;             // x 0 BGRA, 1 video, 2 HDR video; y reads each way for one pixel, 0 a sharp enlargement; z what the pass does; w its strength
    float4 Yuv;              // Kr, Kb
    float4 A, B, C, D;       // what the entry says
    float4 Op[24];           // eight colour steps of three; Op[n].w is the kind, 0 ends them
};

struct V { float4 P : SV_Position; float2 T : TEXCOORD0; float2 Q : TEXCOORD1; };

V Quad(uint i : SV_VertexID)
{
    V o;
    float2 q = float2(i & 1, i >> 1);
    o.P = float4(dot(Place0.xy, q) + Place0.z, dot(Place1.xy, q) + Place1.z, 0, 1);
    o.T = float2(dot(Tex0.xy, q) + Tex0.z, dot(Tex1.xy, q) + Tex1.z);
    o.Q = q;
    return o;
}

// ---------------------------------------------------------------- reading a picture

// Catmull-Rom in nine reads: an enlarged picture stays crisp.
float4 Cubic(Texture2D t, float2 at, float2 size)
{
    float2 p = at * size - 0.5;
    float2 i = floor(p), f = p - i;
    float2 w0 = f * (-0.5 + f * (1 - 0.5 * f));
    float2 w1 = 1 + f * f * (-2.5 + 1.5 * f);
    float2 w2 = f * (0.5 + f * (2 - 1.5 * f));
    float2 w3 = f * f * (-0.5 + 0.5 * f);
    float2 w = w1 + w2;
    float2 lo = Bounds.xy, hi = Bounds.zw;
    float2 a = clamp((i - 0.5) / size, lo, hi), b = clamp((i + 0.5 + w2 / w) / size, lo, hi), c = clamp((i + 2.5) / size, lo, hi);
    float4 r = t.SampleLevel(Lin, float2(a.x, a.y), 0) * (w0.x * w0.y);
    r += t.SampleLevel(Lin, float2(b.x, a.y), 0) * (w.x * w0.y);
    r += t.SampleLevel(Lin, float2(c.x, a.y), 0) * (w3.x * w0.y);
    r += t.SampleLevel(Lin, float2(a.x, b.y), 0) * (w0.x * w.y);
    r += t.SampleLevel(Lin, float2(b.x, b.y), 0) * (w.x * w.y);
    r += t.SampleLevel(Lin, float2(c.x, b.y), 0) * (w3.x * w.y);
    r += t.SampleLevel(Lin, float2(a.x, c.y), 0) * (w0.x * w3.y);
    r += t.SampleLevel(Lin, float2(b.x, c.y), 0) * (w.x * w3.y);
    r += t.SampleLevel(Lin, float2(c.x, c.y), 0) * (w3.x * w3.y);
    return r;
}

// The mean over one pixel of the frame: up to four reads each way (dx, dy: the pixel's sides on the texture).
float4 Mean(Texture2D t, float2 at, float2 dx, float2 dy)
{
    float n = Kind.y;
    float4 sum = 0;
    [loop] for (float y = 0; y < n; y += 1)
        [loop] for (float x = 0; x < n; x += 1)
            sum += t.SampleLevel(Lin, clamp(at + dx * ((x + 0.5) / n - 0.5) + dy * ((y + 0.5) / n - 0.5), Bounds.xy, Bounds.zw), 0);
    return sum / (n * n);
}

float4 Read(Texture2D t, float2 at, float2 size, float2 dx, float2 dy)
{
    if (Kind.y < 0.5)
        return Cubic(t, at, size);
    return Mean(t, at, dx, dy);
}

// HDR10 (PQ, BT.2020) for an SDR picture: to light (1 = the 203-nit white), BT.709's colours, a shoulder on the brightest channel
// (from 0.8 up to a 1000-nit peak), then sRGB.
float3 PqToSdr(float3 e)
{
    float3 p = pow(saturate(e), 1 / 78.84375);
    float3 l = 10000.0 / 203 * pow(max(p - 0.8359375, 0) / (18.8515625 - 18.6875 * p), 1 / 0.1593017578125);
    l = max(float3(dot(l, float3(1.660491, -0.587641, -0.072850)), dot(l, float3(-0.124550, 1.132900, -0.008349)), dot(l, float3(-0.018151, -0.100579, 1.118730))), 0);
    float m = max(l.r, max(l.g, l.b));
    float top = (1000.0 / 203 - 0.8) / 0.2, u = (m - 0.8) / 0.2;
    float kept = m <= 0.8 ? m : min(1, 0.8 + 0.2 * u * (1 + u / (top * top)) / (1 + u));
    l = saturate(l * (m > 0 ? kept / m : 0));
    float3 low = 12.92 * l, high = 1.055 * pow(max(l, 1e-6), 1 / 2.4) - 0.055;
    return float3(l.r <= 0.0031308 ? low.r : high.r, l.g <= 0.0031308 ? low.g : high.g, l.b <= 0.0031308 ? low.b : high.b);
}

// The picture's colour, its alpha multiplied in.
float4 Fetch(float2 at, float2 dx, float2 dy)
{
    if (Kind.x < 0.5)
        return saturate(Read(Tex, at, Size.xy, dx, dy));
    // 16..235 and 16..240 of 8 bits, 64..940 and 64..960 of ten.
    bool ten = Kind.x > 1.5;
    float y = (Read(Tex, at, Size.xy, dx, dy).r - (ten ? 64.0 / 1023 : 16.0 / 255)) * (ten ? 1023.0 / 876 : 255.0 / 219);
    // Colour is half as fine and sits on the left of its two luma columns.
    float2 c = (Read(Uv, at + float2(0.5 / Size.x, 0), Size.xy * 0.5, dx, dy).rg - (ten ? 512.0 / 1023 : 128.0 / 255)) * (ten ? 1023.0 / 896 : 255.0 / 224);
    float r = y + (2 - 2 * Yuv.x) * c.y, b = y + (2 - 2 * Yuv.y) * c.x;
    float3 rgb = float3(r, (y - Yuv.x * r - Yuv.y * b) / (1 - Yuv.x - Yuv.y), b);
    if (ten)
        rgb = PqToSdr(rgb);
    return float4(saturate(rgb), 1);
}

// ---------------------------------------------------------------- colours

float Luma(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }

float Hash(float2 p, float seed)
{
    float3 q = frac(float3(p.x, p.y, p.x) * 0.1031 + seed * 0.137);
    q += dot(q, q.yzx + 33.33);
    return frac((q.x + q.y) * q.z);
}

float Toned(float v, float l, float s, float m, float h)
{
    s *= saturate((0.333 - l) * 4 + 0.5) * 0.7;
    m *= saturate((l - 0.333) * 4 + 0.5) * saturate((1 - l - 0.333) * 4 + 0.5) * 0.7;
    h *= saturate((l + 0.333 - 1) * 4 + 0.5) * 0.7;
    return saturate(v + s + m + h);
}

// A cubic spline over four equal steps: y its heights, m its second derivatives inside (none at its ends).
float Spline(float x, float4 y, float4 m)
{
    float u = saturate(x) * 4;
    float y0 = y.x, y1 = y.y, m0 = 0, m1 = m.x;
    if (u >= 3) { y0 = y.z; y1 = y.w; m0 = m.z; m1 = 0; u -= 3; }
    else if (u >= 2) { y0 = 0.5; y1 = y.z; m0 = m.y; m1 = m.z; u -= 2; }
    else if (u >= 1) { y0 = y.y; y1 = 0.5; m0 = m.x; m1 = m.y; u -= 1; }
    float a = 1 - u;
    return saturate(a * y0 + u * y1 + ((a * a * a - a) * m0 + (u * u * u - u) * m1) / 96);
}

// One step: 1 light, contrast, saturation; 2 a colour balance; 3 a curve; 4 grain; 5 light added; 6 dark corners; 7 a colour matrix; 8 dark lines.
float3 Step(float3 c, float4 a, float4 b, float4 d, float2 pixel)
{
    if (a.w < 0.5)
        return c;
    if (a.w < 1.5)
    {
        // On the video's own scale (16..235), as FFmpeg's eq has it.
        float y = Luma(c), to = saturate((16.0 / 255 + y * 219.0 / 255 - 0.5) * a.y + 0.5 + a.x);
        return saturate((to - 16.0 / 255) * (255.0 / 219) + (c - y) * a.z);
    }
    if (a.w < 2.5)
    {
        float l = max(c.r, max(c.g, c.b)) + min(c.r, min(c.g, c.b));
        return float3(Toned(c.r, l, a.x, b.x, d.x), Toned(c.g, l, a.y, b.y, d.y), Toned(c.b, l, a.z, b.z, d.z));
    }
    if (a.w < 3.5)
        return float3(Spline(c.r, b, d), Spline(c.g, b, d), Spline(c.b, b, d));
    // Grain and lines are drawn on a picture 1080 lines high, whatever size this one is.
    float2 p = pixel / Size.zw, at = floor(p * float2(1080 * Size.z / Size.w, 1080));
    if (a.w < 4.5)
        return saturate(c + (Hash(at, a.y) - 0.5) * a.x + (float3(Hash(at + 17, a.y), 0.5, Hash(at + 41, a.y)) - 0.5) * a.x * 0.6);
    if (a.w < 5.5)
        return saturate(c + a.x);
    if (a.w < 6.5)
    {
        float2 o = (p - 0.5) * Size.zw;
        float k = cos(a.x * min(length(o) / (0.5 * length(Size.zw)), 1));
        return c * (k * k * k * k);
    }
    if (a.w < 7.5)
        return saturate(float3(dot(c, a.xyz), dot(c, b.xyz), dot(c, d.xyz)));
    return frac(at.y / 8) < 0.3 ? c * (1 - a.x) : c;
}

float3 Steps(float3 c, float2 pixel)
{
    c = Step(c, Op[0], Op[1], Op[2], pixel);
    if (Op[3].w > 0.5) c = Step(c, Op[3], Op[4], Op[5], pixel);
    if (Op[6].w > 0.5) c = Step(c, Op[6], Op[7], Op[8], pixel);
    if (Op[9].w > 0.5) c = Step(c, Op[9], Op[10], Op[11], pixel);
    if (Op[12].w > 0.5) c = Step(c, Op[12], Op[13], Op[14], pixel);
    if (Op[15].w > 0.5) c = Step(c, Op[15], Op[16], Op[17], pixel);
    if (Op[18].w > 0.5) c = Step(c, Op[18], Op[19], Op[20], pixel);
    if (Op[21].w > 0.5) c = Step(c, Op[21], Op[22], Op[23], pixel);
    return c;
}

// ---------------------------------------------------------------- the passes

// The clip's picture where it lies in the frame, with the colour steps. A.x: how bright (a blurred background is darker).
float4 Picture(V i) : SV_Target
{
    float4 c = Fetch(i.T, ddx(i.T), ddy(i.T));
    return float4(Steps(c.rgb * A.x, i.P.xy), 1);
}

// The whole frame again (Tex, the same size), changed, then more colour steps. Kind.z: 0 nothing more, 1 sharpened, 2 red and blue moved
// (A.xy, of the width), 3 a soft copy (Other) screened on, 4 mixed with the trail (Other), 5 only a box of it.
float4 Filter(V i) : SV_Target
{
    float3 c = Tex.SampleLevel(Lin, i.T, 0).rgb;
    if (Kind.z > 0.5)
    {
        if (Kind.z < 1.5)
        {
            // The picture less a blur of 5 by 5 (1 2 3 2 1 each way), made of nine reads between texels.
            float2 e = (4.0 / 3) / Size.xy;
            float soft = Luma(Tex.SampleLevel(Lin, i.T + float2(-e.x, -e.y), 0).rgb) + Luma(Tex.SampleLevel(Lin, i.T + float2(e.x, -e.y), 0).rgb)
                + Luma(Tex.SampleLevel(Lin, i.T + float2(-e.x, e.y), 0).rgb) + Luma(Tex.SampleLevel(Lin, i.T + float2(e.x, e.y), 0).rgb);
            float side = Luma(Tex.SampleLevel(Lin, i.T + float2(0, -e.y), 0).rgb) + Luma(Tex.SampleLevel(Lin, i.T + float2(0, e.y), 0).rgb)
                + Luma(Tex.SampleLevel(Lin, i.T + float2(-e.x, 0), 0).rgb) + Luma(Tex.SampleLevel(Lin, i.T + float2(e.x, 0), 0).rgb);
            float own = Luma(c);
            c = saturate(c + (own - (soft * 9 + side * 9 + own * 9) / 81) * Kind.w);
        }
        else if (Kind.z < 2.5)
            c = float3(Tex.SampleLevel(Lin, float2(i.T.x - A.x, i.T.y), 0).r, c.g, Tex.SampleLevel(Lin, float2(i.T.x - A.y, i.T.y), 0).b);
        else if (Kind.z < 3.5)
        {
            float3 soft = Other.SampleLevel(Lin, i.T, 0).rgb;
            c = lerp(c, 1 - (1 - c) * (1 - soft), Kind.w);
        }
        else
            c = lerp(Other.SampleLevel(Lin, i.T, 0).rgb, c, Kind.w);
    }
    return float4(Steps(c, i.P.xy), 1);
}

// A smaller copy: the first step of a blur.
float4 Small(V i) : SV_Target
{
    return Fetch(i.T, ddx(i.T), ddy(i.T));
}

// One direction of a Gaussian, two texels a read. A.xy: one texel along; Kind.w: sigma in texels (at most 5).
float4 Soft(V i) : SV_Target
{
    float s = Kind.w, total = 1;
    float4 sum = Tex.SampleLevel(Lin, i.T, 0);
    [loop] for (float k = 1; k < 3 * s; k += 2)
    {
        float a = exp(-0.5 * k * k / (s * s)), b = exp(-0.5 * (k + 1) * (k + 1) / (s * s)), w = a + b;
        float2 off = A.xy * (k + b / w);
        sum += (Tex.SampleLevel(Lin, clamp(i.T + off, Bounds.xy, Bounds.zw), 0) + Tex.SampleLevel(Lin, clamp(i.T - off, Bounds.xy, Bounds.zw), 0)) * w;
        total += 2 * w;
    }
    return sum / total;
}

// Two parts meeting: Tex goes, Other comes, A.x of the way. Kind.z: 1 fade, 2 through black, 3 wipe, 4 slide.
float4 Mix(V i) : SV_Target
{
    float p = A.x;
    float2 t = i.T;
    if (Kind.z > 3.5)
        t.x = t.x < 1 - p ? t.x + p : t.x - (1 - p);
    float3 first = Tex.SampleLevel(Lin, t, 0).rgb, next = Other.SampleLevel(Lin, t, 0).rgb;
    if (Kind.z < 1.5)
        return float4(lerp(first, next, p), 1);
    if (Kind.z < 2.5)
        return float4(p < 0.5 ? first * (1 - smoothstep(0, 1, p * 2)) : next * smoothstep(0, 1, p * 2 - 1), 1);
    return float4(i.T.x < 1 - p ? first : next, 1);
}

// How much of a point shows under a mask: q in pixels of a box w by h. The edge is one pixel, or as wide as the feather.
float Masked(float2 q, float2 box, float kind, float feather)
{
    float shorter = min(box.x, box.y) / 2;
    float radius = kind > 1.5 ? shorter : shorter * 0.36;
    float2 inside = (kind > 1.5 ? float2(shorter, shorter) : box / 2) - radius;
    float2 d = abs(q - box / 2) - inside;
    float outside = length(max(d, 0)) + min(max(d.x, d.y), 0) - radius;
    return saturate((0.5 - outside) / max(1, feather * shorter));
}

// Something over the picture. Kind.w: its opacity; A: its quad's size in pixels, 1 to soften its edges; B: the mask's box
// (its size, then the quad's corner in it); C: mask, feather; D: the colour that goes (U, V, how near, how soft; soft under 0: none).
float4 LayerOf(V i)
{
    float4 c = Fetch(i.T, ddx(i.T), ddy(i.T));
    float k = Kind.w;
    if (D.w >= 0 && c.a > 0)
    {
        float3 rgb = c.rgb / c.a;
        float2 uv = float2(dot(rgb, float3(-0.168736, -0.331264, 0.5)), dot(rgb, float3(0.5, -0.418688, -0.081312))) + 0.5;
        float stays = saturate((length(uv - D.xy) * 0.7071 - D.z) / max(D.w, 0.004));
        // The colour's own light on what is left at the edges goes too.
        k *= stays;
    }
    if (C.x > 0.5)
        k *= Masked(i.Q * A.xy + B.zw, B.xy, C.x, C.y);
    if (A.z > 0.5)
    {
        float2 e = min(i.Q, 1 - i.Q) * A.xy;
        k *= saturate(e.x + 0.5) * saturate(e.y + 0.5);
    }
    return c * k;
}

float4 Layer(V i) : SV_Target { return LayerOf(i); }
// Multiplied by what is under it (the blend state does that): white where nothing is.
float4 LayerMultiply(V i) : SV_Target
{
    float4 c = LayerOf(i);
    return float4(c.rgb + 1 - c.a, 1);
}
// An overlay reads what is under it (Other: the frame so far).
float4 LayerOverlay(V i) : SV_Target
{
    float4 c = LayerOf(i);
    float3 under = Other.SampleLevel(Lin, i.P.xy / Size.zw, 0).rgb, over = c.a > 0 ? c.rgb / c.a : 0;
    float3 low = 2 * under * over, high = 1 - 2 * (1 - under) * (1 - over);
    float3 mixed = float3(under.r < 0.5 ? low.r : high.r, under.g < 0.5 ? low.g : high.g, under.b < 0.5 ? low.b : high.b);
    return float4(mixed * c.a, c.a);
}

// A blurred box: its place in the frame read from the soft copy (Other). A.xy: the copy's corner in the frame, A.zw one over its size.
float4 Box(V i) : SV_Target
{
    return float4(Other.SampleLevel(Lin, (i.P.xy - A.xy) * A.zw, 0).rgb, 1);
}
