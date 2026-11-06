// AMD FidelityFX Contrast Adaptive Sharpening (CAS, the non-scaling form) as an mpv-style RGB
// hook, written for predatarr from AMD's published algorithm (ffx_cas.h).
//
// Copyright (c) 2020 Advanced Micro Devices, Inc. All rights reserved.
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

//!DESC CAS
//!HOOK MAIN
//!BIND HOOKED

// 0 is the least sharpening, 1 the most.
#ifndef SHARPNESS
#define SHARPNESS 0.4
#endif

vec4 hook() {
	//  a b c
	//  d e f
	//  g h i
	vec3 a = HOOKED_texOff(vec2(-1.0, -1.0)).rgb;
	vec3 b = HOOKED_texOff(vec2(0.0, -1.0)).rgb;
	vec3 c = HOOKED_texOff(vec2(1.0, -1.0)).rgb;
	vec3 d = HOOKED_texOff(vec2(-1.0, 0.0)).rgb;
	vec4 E = HOOKED_tex(HOOKED_pos);
	vec3 e = E.rgb;
	vec3 f = HOOKED_texOff(vec2(1.0, 0.0)).rgb;
	vec3 g = HOOKED_texOff(vec2(-1.0, 1.0)).rgb;
	vec3 h = HOOKED_texOff(vec2(0.0, 1.0)).rgb;
	vec3 i = HOOKED_texOff(vec2(1.0, 1.0)).rgb;

	// Soft minimum and maximum: the cross plus the whole 3x3.
	vec3 mnRGB = min(min(min(d, e), min(f, b)), h);
	vec3 mnRGB2 = min(mnRGB, min(min(a, c), min(g, i)));
	mnRGB += mnRGB2;
	vec3 mxRGB = max(max(max(d, e), max(f, b)), h);
	vec3 mxRGB2 = max(mxRGB, max(max(a, c), max(g, i)));
	mxRGB += mxRGB2;

	// How much room there is to sharpen before clipping, shaped by a square root.
	vec3 amp = clamp(min(mnRGB, 2.0 - mxRGB) / max(mxRGB, vec3(1.0 / 65536.0)), 0.0, 1.0);
	amp = sqrt(amp);
	float peak = -1.0 / mix(8.0, 5.0, clamp(float(SHARPNESS), 0.0, 1.0));
	vec3 w = amp * peak;
	vec3 outC = clamp(((b + d + f + h) * w + e) / (1.0 + 4.0 * w), 0.0, 1.0);
	return vec4(outC, E.a);
}
