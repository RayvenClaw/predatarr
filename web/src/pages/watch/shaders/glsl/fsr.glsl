// AMD FidelityFX Super Resolution 1.0 (EASU upscale + RCAS sharpen) as an mpv-style RGB hook,
// written for predatarr from AMD's published algorithm (ffx_fsr1.h).
//
// Copyright (c) 2021 Advanced Micro Devices, Inc. All rights reserved.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

//!DESC FSR-EASU
//!HOOK MAIN
//!BIND HOOKED
//!WIDTH OUTPUT.w
//!HEIGHT OUTPUT.h
//!WHEN OUTPUT.w MAIN.w > OUTPUT.h MAIN.h > *

vec3 easuTap(vec2 at) {
	return HOOKED_tex((at + 0.5) * HOOKED_pt).rgb;
}

// Luma times two, as FSR approximates it.
float easuLuma(vec3 c) {
	return c.b * 0.5 + (c.r * 0.5 + c.g);
}

// Direction and length of the edge, from one texel of the 2x2 quad and its four neighbours.
void easuSet(inout vec2 dir, inout float len, float w, float lA, float lB, float lC, float lD, float lE) {
	float dc = lD - lC;
	float cb = lC - lB;
	float lenX = max(abs(dc), abs(cb));
	lenX = lenX > 0.0 ? 1.0 / lenX : 0.0;
	float dirX = lD - lB;
	dir.x += dirX * w;
	lenX = clamp(abs(dirX) * lenX, 0.0, 1.0);
	len += lenX * lenX * w;
	float ec = lE - lC;
	float ca = lC - lA;
	float lenY = max(abs(ec), abs(ca));
	lenY = lenY > 0.0 ? 1.0 / lenY : 0.0;
	float dirY = lE - lA;
	dir.y += dirY * w;
	lenY = clamp(abs(dirY) * lenY, 0.0, 1.0);
	len += lenY * lenY * w;
}

// One tap of the approximated, stretched and rotated Lanczos kernel.
void easuTapF(inout vec3 aC, inout float aW, vec2 off, vec2 dir, vec2 len, float lob, float clp, vec3 c) {
	vec2 v = vec2(dot(off, dir), dot(off, vec2(-dir.y, dir.x))) * len;
	float d2 = min(dot(v, v), clp);
	float wB = 0.4 * d2 - 1.0;
	float wA = lob * d2 - 1.0;
	wB *= wB;
	wA *= wA;
	wB = 1.5625 * wB - 0.5625;
	float w = wB * wA;
	aW += w;
	aC += w * c;
}

vec4 hook() {
	// Position in source texels, relative to the top-left texel f of the 2x2 quad:
	//    b c
	//  e f g h
	//  i j k l
	//    n o
	vec2 pp = HOOKED_pos * HOOKED_size - 0.5;
	vec2 fp = floor(pp);
	pp -= fp;
	vec3 b = easuTap(fp + vec2(0.0, -1.0));
	vec3 c = easuTap(fp + vec2(1.0, -1.0));
	vec3 e = easuTap(fp + vec2(-1.0, 0.0));
	vec3 f = easuTap(fp);
	vec3 g = easuTap(fp + vec2(1.0, 0.0));
	vec3 h = easuTap(fp + vec2(2.0, 0.0));
	vec3 i = easuTap(fp + vec2(-1.0, 1.0));
	vec3 j = easuTap(fp + vec2(0.0, 1.0));
	vec3 k = easuTap(fp + vec2(1.0, 1.0));
	vec3 l = easuTap(fp + vec2(2.0, 1.0));
	vec3 n = easuTap(fp + vec2(0.0, 2.0));
	vec3 o = easuTap(fp + vec2(1.0, 2.0));
	float bL = easuLuma(b), cL = easuLuma(c), eL = easuLuma(e), fL = easuLuma(f);
	float gL = easuLuma(g), hL = easuLuma(h), iL = easuLuma(i), jL = easuLuma(j);
	float kL = easuLuma(k), lL = easuLuma(l), nL = easuLuma(n), oL = easuLuma(o);

	vec2 dir = vec2(0.0);
	float len = 0.0;
	easuSet(dir, len, (1.0 - pp.x) * (1.0 - pp.y), bL, eL, fL, gL, jL);
	easuSet(dir, len, pp.x * (1.0 - pp.y), cL, fL, gL, hL, kL);
	easuSet(dir, len, (1.0 - pp.x) * pp.y, fL, iL, jL, kL, nL);
	easuSet(dir, len, pp.x * pp.y, gL, jL, kL, lL, oL);

	float dirR = dot(dir, dir);
	bool zro = dirR < 1.0 / 32768.0;
	dirR = zro ? 1.0 : inversesqrt(dirR);
	dir.x = zro ? 1.0 : dir.x;
	dir *= dirR;
	len = len * 0.5;
	len *= len;
	float stretch = dot(dir, dir) / max(abs(dir.x), abs(dir.y));
	vec2 len2 = vec2(1.0 + (stretch - 1.0) * len, 1.0 - 0.5 * len);
	float lob = 0.5 - 0.29 * len;
	float clp = 1.0 / lob;

	vec3 aC = vec3(0.0);
	float aW = 0.0;
	easuTapF(aC, aW, vec2(0.0, -1.0) - pp, dir, len2, lob, clp, b);
	easuTapF(aC, aW, vec2(1.0, -1.0) - pp, dir, len2, lob, clp, c);
	easuTapF(aC, aW, vec2(-1.0, 1.0) - pp, dir, len2, lob, clp, i);
	easuTapF(aC, aW, vec2(0.0, 1.0) - pp, dir, len2, lob, clp, j);
	easuTapF(aC, aW, vec2(0.0, 0.0) - pp, dir, len2, lob, clp, f);
	easuTapF(aC, aW, vec2(-1.0, 0.0) - pp, dir, len2, lob, clp, e);
	easuTapF(aC, aW, vec2(1.0, 1.0) - pp, dir, len2, lob, clp, k);
	easuTapF(aC, aW, vec2(2.0, 1.0) - pp, dir, len2, lob, clp, l);
	easuTapF(aC, aW, vec2(2.0, 0.0) - pp, dir, len2, lob, clp, h);
	easuTapF(aC, aW, vec2(1.0, 0.0) - pp, dir, len2, lob, clp, g);
	easuTapF(aC, aW, vec2(1.0, 2.0) - pp, dir, len2, lob, clp, o);
	easuTapF(aC, aW, vec2(0.0, 2.0) - pp, dir, len2, lob, clp, n);

	// No ringing past the four nearest texels.
	vec3 mn = min(min(f, g), min(j, k));
	vec3 mx = max(max(f, g), max(j, k));
	return vec4(clamp(aC / aW, mn, mx), 1.0);
}

//!DESC FSR-RCAS
//!HOOK MAIN
//!BIND HOOKED

// Sharpening in stops: 0 is the most, every 1.0 halves it.
#ifndef SHARPNESS
#define SHARPNESS 0.2
#endif
#define RCAS_LIMIT (0.25 - (1.0 / 16.0))

float rcasLuma(vec3 c) {
	return c.b * 0.5 + (c.r * 0.5 + c.g);
}

vec4 hook() {
	//    b
	//  d e f
	//    h
	vec3 b = HOOKED_texOff(vec2(0.0, -1.0)).rgb;
	vec3 d = HOOKED_texOff(vec2(-1.0, 0.0)).rgb;
	vec4 E = HOOKED_tex(HOOKED_pos);
	vec3 e = E.rgb;
	vec3 f = HOOKED_texOff(vec2(1.0, 0.0)).rgb;
	vec3 h = HOOKED_texOff(vec2(0.0, 1.0)).rgb;
	float bL = rcasLuma(b), dL = rcasLuma(d), eL = rcasLuma(e), fL = rcasLuma(f), hL = rcasLuma(h);

	// Less sharpening where the neighbourhood looks like noise.
	float nz = 0.25 * (bL + dL + fL + hL) - eL;
	float range = max(max(max(bL, dL), max(eL, fL)), hL) - min(min(min(bL, dL), min(eL, fL)), hL);
	nz = range > 0.0 ? clamp(abs(nz) / range, 0.0, 1.0) : 0.0;
	nz = -0.5 * nz + 1.0;

	vec3 mn4 = min(min(b, d), min(f, h));
	vec3 mx4 = max(max(b, d), max(f, h));
	vec3 hitMin = min(mn4, e) / max(4.0 * mx4, vec3(1.0 / 65536.0));
	vec3 hitMax = (1.0 - max(mx4, e)) / min(4.0 * mn4 - 4.0, vec3(-1.0 / 65536.0));
	vec3 lobeRGB = max(-hitMin, hitMax);
	float lobe = max(-RCAS_LIMIT, min(max(lobeRGB.r, max(lobeRGB.g, lobeRGB.b)), 0.0)) * exp2(-float(SHARPNESS));
	lobe *= nz;
	vec3 outC = (lobe * (b + d + h + f) + e) / (4.0 * lobe + 1.0);
	return vec4(outC, E.a);
}
