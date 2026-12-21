#define RS "RootConstants(num32BitConstants=16, b0), DescriptorTable(UAV(u0), SRV(t0)), " \
    "StaticSampler(s0, filter=FILTER_MIN_MAG_LINEAR_MIP_POINT, addressU=TEXTURE_ADDRESS_CLAMP, " \
    "addressV=TEXTURE_ADDRESS_CLAMP, addressW=TEXTURE_ADDRESS_CLAMP)"
cbuffer Params : register(b0) {
    uint size_x; uint size_y; uint size_z;
    // The most the table is to hold, in nits: the peak over the gain the title's blit
    // gives after the table.
    float peak_nits;
    // 1: RenoDRT; 0: the title's own table, graded.
    uint renodrt;
    // The dials (1 changes nothing).
    float contrast; float highlights; float shadows;
    float saturation; float highlight_saturation;
    // The dials (0 changes nothing).
    float blowout; float hue_correction; float flare;
    // The scene brightness that reaches the peak; 0: the curve's own.
    float white_clip;
    // A dial changes something.
    uint graded;
    uint unused;
};
RWTexture3D<float4> lut_out : register(u0);
// The title's own table (its copy), same size, format and coordinates as lut_out.
Texture3D<float4> lut_vanilla : register(t0);
SamplerState clamp_linear : register(s0);

static const float3 LUMA_709 = float3(0.2126, 0.7152, 0.0722);
static const float3 LUMA_AP1 = float3(0.2722287, 0.6740818, 0.0536895);
static const float3x3 BT709_TO_AP1 = {
    0.6130974, 0.3395231, 0.0473795,
    0.0701937, 0.9163539, 0.0134524,
    0.0206156, 0.1095698, 0.8698146,
};
static const float3x3 AP1_TO_BT709 = {
     1.7050510, -0.6217920, -0.0832590,
    -0.1302564,  1.1408047, -0.0105483,
    -0.0240034, -0.1289690,  1.1529724,
};
static const float3x3 BT709_2_OKLABLMS = {
    0.4122214708, 0.5363325363, 0.0514459929,
    0.2119034982, 0.6806995451, 0.1073969566,
    0.0883024619, 0.2817188376, 0.6299787005,
};
static const float3x3 OKLABLMS_2_OKLAB = {
    0.2104542553,  0.7936177850, -0.0040720468,
    1.9779984951, -2.4285922050,  0.4505937099,
    0.0259040371,  0.7827717662, -0.8086757660,
};
static const float3x3 OKLAB_2_OKLABLMS = {
    1.0,  0.3963377774,  0.2158037573,
    1.0, -0.1055613458, -0.0638541728,
    1.0, -0.0894841775, -1.2914855480,
};
static const float3x3 OKLABLMS_2_BT709 = {
     4.0767416621, -3.3077115913,  0.2309699292,
    -1.2684380046,  2.6097574011, -0.3413193965,
    -0.0041960863, -0.7034186147,  1.7076147010,
};

float3 sgn_cbrt(float3 v) {
    float3 sgn = float3(v.x < 0.0 ? -1.0 : 1.0, v.y < 0.0 ? -1.0 : 1.0, v.z < 0.0 ? -1.0 : 1.0);
    return sgn * pow(abs(v), 1.0 / 3.0);
}

float3 bt709_to_oklab(float3 bt709) {
    float3 lms = sgn_cbrt(mul(BT709_2_OKLABLMS, bt709));
    return mul(OKLABLMS_2_OKLAB, lms);
}

float3 oklab_to_bt709(float3 oklab) {
    float3 lms = mul(OKLAB_2_OKLABLMS, oklab);
    lms = lms * lms * lms;
    return mul(OKLABLMS_2_BT709, lms);
}

// clshortfuse/renodx daniele.hlsl (the Daniele curve; its output is in units of the reference
// white, mid grey `c` at `c_d` hundredths of it). `hit`: the scene value that reaches the
// peak; 0 for the curve's own, 128 to 256 by the peak.
float tm_daniele(float x, float n, float g, float c, float c_d, float t_1, float hit) {
    if (x <= 0.0) return 0.0;
    float n_r = 100.0;
    float r_hit_min = 128.0;
    float r_hit_max = 256.0;
    float m_0 = max(n / n_r, 1.05);
    float m_1 = 0.5 * (m_0 + sqrt(m_0 * (m_0 + 4.0 * t_1)));
    float r_hit = hit > 0.0
        ? hit
        : r_hit_min + ((r_hit_max - r_hit_min) * (log(m_0) / log(10000.0 / 100.0)));
    float u = pow((r_hit / m_1) / ((r_hit / m_1) + 1.0), g);
    float m = m_1 / max(u, 1e-6);
    float c_t = c_d / n_r;
    float g_ip = 0.5 * (c_t + sqrt(c_t * (c_t + 4.0 * t_1)));
    float p1 = clamp(pow(max(g_ip / m, 1e-7), 1.0 / g), 1e-6, 0.9999);
    float g_ipp2 = -m_1 * p1 / (p1 - 1.0);
    float w_2 = c / max(g_ipp2, 1e-6);
    float s_2 = w_2 * m_1;
    float u_2 = pow((r_hit / m_1) / ((r_hit / m_1) + w_2), g);
    float m_2 = m_1 / max(u_2, 1e-6);
    float ts = pow(x / (x + s_2), g) * m_2;
    return clamp((ts * ts) / max(ts + t_1, 1e-6), 0.0, m_0);
}

// The title's shaper: a table coordinate's scene colour, and back.
float3 shaper_decode(float3 u) {
    return max(0.0, 0.18 * exp2(14.0 * (u - 0.4183773)) - 0.00310498);
}

float3 shaper_encode(float3 c) {
    return 0.4183773 + log2((max(c, 0.0) + 0.00310498) / 0.18) / 14.0;
}

// What the title's own table holds for scene colour `c`, between its cells.
float3 vanilla_at(float3 c) {
    float3 cells = float3(size_x, size_y, size_z);
    float3 u = saturate(shaper_encode(c));
    return max(0.0, lut_vanilla.SampleLevel(clamp_linear, (u * (cells - 1.0) + 0.5) / cells, 0.0).rgb);
}

// The scene colour with its chroma scaled in OkLab; what leaves BT.709 is brought back toward
// its own grey.
float3 saturated(float3 c, float amount) {
    float3 lab = bt709_to_oklab(c);
    lab.yz *= max(amount, 0.0);
    c = oklab_to_bt709(lab);
    float low = min(c.r, min(c.g, c.b));
    if (low < 0.0) {
        float y = max(dot(c, LUMA_709), 0.0);
        c = lerp(y, c, saturate(y / (y - low)));
    }
    return max(c, 0.0);
}

// The dials that act on the scene colour (after hdr-larp's rdx_apply_user_grading, here in
// linear BT.709 and with no exposure of its own).
float3 grade(float3 c) {
    float y = dot(c, LUMA_709);
    if (y > 1e-6) {
        float y_new = y;
        if (abs(contrast - 1.0) > 0.001) {
            y_new = pow(max(y_new / 0.18, 1e-6), max(contrast, 0.05)) * 0.18;
        }
        if (abs(highlights - 1.0) > 0.001 && y_new > 0.18) {
            y_new = pow(y_new / 0.18, max(highlights, 0.05)) * 0.18;
        }
        if (abs(shadows - 1.0) > 0.001 && y_new < 0.18) {
            y_new = pow(saturate(y_new / 0.18), exp2(1.0 - clamp(shadows, 0.0, 2.0))) * 0.18;
        }
        if (flare > 0.001) {
            y_new = y_new * (y_new / (y_new + flare * 0.005));
        }
        c *= y_new / y;
    }
    float bright = dot(c, LUMA_709);
    if (abs(saturation - 1.0) > 0.001) {
        c = saturated(c, saturation);
    }
    if (abs(highlight_saturation - 1.0) > 0.001 && bright > 0.18) {
        // Six stops over mid grey is all of it.
        c = saturated(c, lerp(1.0, highlight_saturation, smoothstep(0.18, 0.18 * 64.0, bright)));
    }
    return c;
}

[RootSignature(RS)]
[numthreads(8, 8, 4)]
void main(uint3 tid : SV_DispatchThreadID) {
    if (tid.x >= size_x || tid.y >= size_y || tid.z >= size_z) return;
    float3 denom = float3(size_x - 1u, size_y - 1u, size_z - 1u);
    float3 c = shaper_decode(float3(tid) / denom);
    // The title's own table for the cell's colour, or for what the dials make of it.
    float3 vanilla = max(0.0, lut_vanilla.Load(int4(tid, 0)).rgb);
    if (graded != 0u) {
        c = grade(c);
        vanilla = vanilla_at(c);
    }
    // The reference white the curve works in: the one that puts the curve's mid grey, near a
    // tenth of it (a little off with the peak), at the title's. A table with no mid grey to
    // speak of (a faded picture) stays the title's.
    float mid = dot(vanilla_at(0.18), LUMA_AP1);
    float white = 10.0 * mid;
    if (renodrt == 0u || !(white > 1.0) || !(peak_nits > white)) {
        lut_out[tid] = float4(vanilla, 1.0);
        return;
    }
    white = mid / tm_daniele(0.18, max(peak_nits / white, 1.05) * 100.0, 1.15, 0.18, 10.0, 0.015, white_clip);

    float y_original = dot(c, LUMA_709);
    float peak_ratio = max(peak_nits / white, 1.05);
    float y_new = tm_daniele(y_original, peak_ratio * 100.0, 1.15, 0.18, 10.0, 0.015, white_clip);
    float3 mapped = (y_original > 1e-6) ? c * (y_new / y_original) : 0.0;

    // clshortfuse/renodx reno_drt.hlsl: the curve's lightness in OkLab, with the chroma of the
    // title's own table for that lightness; the hue the table's, or toward the scene colour's
    // (which the curve, a scale of the colour, keeps) by the dial.
    float3 lab = bt709_to_oklab(mapped);
    float chroma = length(lab.yz);
    float2 hue = chroma > 1e-6 ? lab.yz / chroma : 0.0;
    float3 vanilla_lab = bt709_to_oklab(mul(AP1_TO_BT709, vanilla / white));
    if (vanilla_lab.x > 1e-6) {
        float vanilla_chroma = length(vanilla_lab.yz);
        if (vanilla_chroma > 1e-6) {
            float2 own = vanilla_lab.yz / vanilla_chroma;
            float2 between = lerp(own, chroma > 1e-6 ? hue : own, saturate(hue_correction));
            float span = length(between);
            hue = span > 1e-5 ? between / span : own;
        }
        chroma = vanilla_chroma * (lab.x / vanilla_lab.x);
    }
    // The brightest lose their colour (after hdr-larp's rdx_finish_tonemap).
    if (blowout > 0.001 && y_new > 0.1) {
        float t = saturate((y_new - 0.1) / max(peak_ratio - 0.1, 0.1));
        chroma *= max(0.0, 1.0 - saturate(blowout * t * t));
    }
    lab.yz = hue * chroma;

    float3 ap1 = max(0.0, mul(BT709_TO_AP1, oklab_to_bt709(lab)));
    float max_c = max(ap1.r, max(ap1.g, ap1.b));
    if (max_c > peak_ratio) {
        ap1 *= peak_ratio / max_c;
    }
    // Below scene mid grey the title's own table, the curve's taking over toward it: the two
    // are the same grey there.
    float ours = saturate(y_original / 0.18);
    lut_out[tid] = float4(lerp(vanilla, ap1 * white, ours), 1.0);
}
