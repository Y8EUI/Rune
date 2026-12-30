// Draws the pointer or the camera straight onto a video picture (NV12 or P010): once on its brightness, once on its colour.
cbuffer C : register(b0) {
    float4 place;   // left, top, right, bottom in clip space
    float4 from;    // the part of the source
    float4 how;     // x: round, y: colour key, z: HDR picture, w: nits of SDR white
    float4 key;     // cb, cr, similarity, smoothness
    float4 size;    // width and height in pixels, z: spill
};
Texture2D a : register(t0);
Texture2D b : register(t1);
SamplerState s : register(s0);
struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; float2 at : TEXCOORD1; };

V vs(uint i : SV_VertexID) {
    float2 k = float2(i & 1, i >> 1);
    V v;
    v.pos = float4(lerp(place.x, place.z, k.x), lerp(place.y, place.w, k.y), 0, 1);
    v.uv = lerp(from.xy, from.zw, k);
    v.at = k;
    return v;
}
float3 pq(float3 nits) {
    float3 p = pow(saturate(nits / 10000), 0.1593017578);
    return pow((0.8359375 + 18.8515625 * p) / (1 + 18.6875 * p), 78.84375);
}
float3 linear709(float3 c) { return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4); }
// SDR sRGB to the picture's own Y, Cb, Cr (0..1, limited range).
float3 yuv(float3 rgb) {
    if (how.z > 0.5) {
        float3 l = linear709(rgb);
        float3 w = float3(dot(l, float3(0.6274, 0.3293, 0.0433)), dot(l, float3(0.0691, 0.9195, 0.0114)), dot(l, float3(0.0164, 0.0880, 0.8956)));
        float3 e = pq(w * how.w);
        float y = dot(e, float3(0.2627, 0.6780, 0.0593));
        // Ten bits at the top of sixteen.
        return float3(64 + 876 * y, 512 + 896 * (e.b - y) / 1.8814, 512 + 896 * (e.r - y) / 1.4746) * 64 / 65535;
    }
    float y = dot(rgb, float3(0.2126, 0.7152, 0.0722));
    return float3(16 + 219 * y, 128 + 224 * (rgb.b - y) / 1.8556, 128 + 224 * (rgb.r - y) / 1.5748) / 255;
}
float4 pointer(V v) {
    float4 c = a.Sample(s, v.uv);
    return float4(yuv(c.a > 0 ? c.rgb / c.a : 0), c.a);
}
float4 camera(V v) {
    float3 c = float3(a.Sample(s, v.uv).r, b.Sample(s, v.uv).rg);
    float alpha = 1;
    if (how.x > 0.5) {
        float d = length((v.at - 0.5) * size.xy);
        alpha = saturate(min(size.x, size.y) / 2 - d);
    }
    if (how.y > 0.5) {
        float d = distance(c.yz, key.xy);
        float edge = max(d - key.z, 0);
        alpha *= pow(saturate(edge / key.w), 1.5);
        // The screen's light on hair and shoulders goes grey.
        c.yz = lerp(float2(0.502, 0.502), c.yz, pow(saturate(edge / size.z), 1.5));
    }
    if (how.z > 0.5) {
        float y = (c.x * 255 - 16) / 219, cb = (c.y * 255 - 128) / 224, cr = (c.z * 255 - 128) / 224;
        c = yuv(saturate(float3(y + 1.5748 * cr, y - 0.1873 * cb - 0.4681 * cr, y + 1.8556 * cb)));
    }
    return float4(c, alpha);
}
float4 pointer_y(V v) : SV_Target { float4 c = pointer(v); return float4(c.x, 0, 0, c.a); }
float4 pointer_c(V v) : SV_Target { float4 c = pointer(v); return float4(c.yz, 0, c.a); }
float4 camera_y(V v) : SV_Target { float4 c = camera(v); return float4(c.x, 0, 0, c.a); }
float4 camera_c(V v) : SV_Target { float4 c = camera(v); return float4(c.yz, 0, c.a); }
// One value everywhere: the colour pass (see `Painter::saturate`).
float4 flat_colour(V v) : SV_Target { return key; }
