// Compiled once per converter with IN, OUT, PLANE (0 RGB or luma, 1 chroma), TAPS (1 or 4) and OVER set.
Texture2DArray<float4> t0 : register(t0);   // RGB, or luma
Texture2DArray<float4> t1 : register(t1);   // chroma
SamplerState s0 : register(s0);
cbuffer C : register(b0) {
    float4 part;    // the source's part: corner, size (0..1)
    float4 turn;    // rotation and mirror around the middle
    float4 edge;    // the part less half a texel, so the filter takes nothing from outside
    float4 more;    // output pixel (x, y), half a source pixel in x, SDR white in nits
    float4 over;    // overlay's strength
};
#define SRGB 0
#define SCRGB 1
#define HDR10 2
#define VIDEO 3
#define VIDEOHDR 4

void vs(uint i : SV_VertexID, out float4 pos : SV_Position, out float2 uv : TEXCOORD0) {
    uv = float2((i << 1) & 2, i & 2);
    pos = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}

float3 from_srgb(float3 c) { return c <= 0.04045 ? c / 12.92 : pow(abs(c + 0.055) / 1.055, 2.4); }
float3 to_srgb(float3 c) { return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(abs(c), 1 / 2.4) - 0.055; }
float3 from_pq(float3 v) {
    float3 p = pow(saturate(v), 1 / 78.84375);
    return 10000 * pow(max(p - 0.8359375, 0) / (18.8515625 - 18.6875 * p), 1 / 0.1593017578125);
}
float3 to_pq(float3 nits) {
    float3 p = pow(saturate(nits / 10000), 0.1593017578125);
    return pow((0.8359375 + 18.8515625 * p) / (1 + 18.6875 * p), 78.84375);
}
static const float3x3 TO_2020 = { 0.627404, 0.329283, 0.043313, 0.069097, 0.919540, 0.011362, 0.016391, 0.088013, 0.895595 };
static const float3x3 TO_709 = { 1.660491, -0.587641, -0.072850, -0.124550, 1.132900, -0.008349, -0.018151, -0.100579, 1.118730 };

float4 fetch(float2 uv) {
    float2 p = uv - 0.5;
    p = float2(dot(p, turn.xy), dot(p, turn.zw)) + 0.5;
    p = clamp(part.xy + p * part.zw, edge.xy, edge.zw);
#if IN == VIDEO || IN == VIDEOHDR
    float y = t0.SampleLevel(s0, float3(p, 0), 0).r;
    float2 c = t1.SampleLevel(s0, float3(p.x + more.z, p.y, 0), 0).rg;
  #if IN == VIDEO
    y = (y * 255 - 16) / 219; c = (c * 255 - 128) / 224;
    float3 rgb = float3(y + 1.5748 * c.y, y - 0.187324 * c.x - 0.468124 * c.y, y + 1.8556 * c.x);
  #else
    y = (y * 1023.984375 - 64) / 876; c = (c * 1023.984375 - 512) / 896;
    float3 rgb = float3(y + 1.4746 * c.y, y - 0.164553 * c.x - 0.571353 * c.y, y + 1.8814 * c.x);
  #endif
    return float4(saturate(rgb), 1);
#else
    return t0.SampleLevel(s0, float3(p, 0), 0);
#endif
}
float4 filtered(float2 uv) {
    float2 d = more.xy;
#if PLANE == 1
    // The chroma sample sits on the left one of its two luma columns.
  #if TAPS == 4
    return (fetch(uv + d * float2(0, -0.25)) + fetch(uv + d * float2(-0.5, -0.25)) + fetch(uv + d * float2(0, 0.25)) + fetch(uv + d * float2(-0.5, 0.25))) / 4;
  #else
    return (fetch(uv) + fetch(uv + d * float2(-0.5, 0))) / 2;
  #endif
#elif TAPS == 4
    return (fetch(uv + d * float2(-0.25, -0.25)) + fetch(uv + d * float2(0.25, -0.25)) + fetch(uv + d * float2(-0.25, 0.25)) + fetch(uv + d * float2(0.25, 0.25))) / 4;
#else
    return fetch(uv);
#endif
}
float4 ps(float4 pos : SV_Position, float2 uv : TEXCOORD0) : SV_Target {
    float4 c = filtered(uv);
    float a = 1;
    float white = more.w;
#if OVER
    a = c.a;
    c.rgb = a > 0 ? c.rgb / a : 0;
#endif
#define IN_SDR (IN == SRGB || IN == VIDEO)
#define OUT_SDR (OUT == SRGB || OUT == VIDEO)
#if IN_SDR && !OUT_SDR
    c.rgb = to_pq(mul(TO_2020, from_srgb(saturate(c.rgb))) * white);
#elif !IN_SDR && !OUT_SDR && IN == SCRGB
    c.rgb = to_pq(max(mul(TO_2020, c.rgb * 80), 0));
#elif !IN_SDR && OUT_SDR
  #if IN == SCRGB
    float3 l = max(mul(TO_2020, c.rgb * 80), 0) / white;
  #else
    float3 l = from_pq(c.rgb) / white;
  #endif
    // As it is up to 80 % of SDR white, everything brighter eased in below 1 with its hue kept.
    float m = max(l.r, max(l.g, l.b));
    if (m > 0.8) { float t = (m - 0.8) / 0.2; l *= (0.8 + 0.2 * t / (1 + t)) / m; }
    c.rgb = to_srgb(saturate(mul(TO_709, l)));
#endif
#if OUT == VIDEO || OUT == VIDEOHDR
    float3 v = saturate(c.rgb);
  #if OUT == VIDEO
    float y = dot(v, float3(0.2126, 0.7152, 0.0722));
    float2 k = float2((v.b - y) / 1.8556, (v.r - y) / 1.5748);
    y = (16 + 219 * y) / 255; k = (128 + 224 * k) / 255;
  #else
    float y = dot(v, float3(0.2627, 0.6780, 0.0593));
    float2 k = float2((v.b - y) / 1.8814, (v.r - y) / 1.4746);
    y = round(64 + 876 * y) * 64 / 65535; k = round(512 + 896 * k) * 64 / 65535;
  #endif
  #if PLANE == 1
    float4 o = float4(k, 0, 1);
  #else
    float4 o = float4(y, 0, 0, 1);
  #endif
#else
    float4 o = float4(saturate(c.rgb), 1);
#endif
    a *= over.x;
#if OVER
    return float4(o.rgb * a, a);
#elif OUT == SRGB && IN == SRGB
    return float4(c.rgb, c.a);
#else
    return o;
#endif
}
