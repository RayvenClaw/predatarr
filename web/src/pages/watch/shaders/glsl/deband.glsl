// Debanding for predatarr: smooths the steps that low-bitrate video leaves in skies, gradients and
// dark scenes, and adds a little grain so that new steps do not form. Each pass compares the pixel
// with the average of four samples on a random circle and takes the average where the two are
// close; the circle grows and the threshold shrinks from pass to pass, so edges stay sharp.
// Written for predatarr (the idea is flash3kyuu's); no code is taken from another project.

//!DESC Deband
//!HOOK MAIN
//!BIND HOOKED

// The largest difference (0..1) still treated as a band.
#ifndef THRESHOLD
#define THRESHOLD 0.016
#endif
// How far away, in source pixels, samples may be.
#ifndef RANGE
#define RANGE 16.0
#endif
#ifndef ITERATIONS
#define ITERATIONS 4
#endif
// Grain strength (0..1).
#ifndef GRAIN
#define GRAIN 0.012
#endif

uint pcg(uint v) {
	uint state = v * 747796405u + 2891336453u;
	uint word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
	return (word >> 22u) ^ word;
}

float next(inout uint seed) {
	seed = pcg(seed);
	return float(seed) * (1.0 / 4294967296.0);
}

vec4 hook() {
	uvec2 px = uvec2(HOOKED_pos * HOOKED_size);
	uint seed = pcg(px.x ^ pcg(px.y ^ pcg(uint(frame))));
	vec4 c = HOOKED_tex(HOOKED_pos);
	vec3 res = c.rgb;
	for (int it = 1; it <= ITERATIONS; it++) {
		float r = RANGE * float(it) / float(ITERATIONS) * next(seed);
		float t = 6.2831853 * next(seed);
		vec2 o = vec2(cos(t), sin(t)) * r * HOOKED_pt;
		vec2 q = vec2(-o.y, o.x);
		vec3 avg = 0.25 * (HOOKED_tex(HOOKED_pos + o).rgb + HOOKED_tex(HOOKED_pos - o).rgb
			+ HOOKED_tex(HOOKED_pos + q).rgb + HOOKED_tex(HOOKED_pos - q).rgb);
		vec3 diff = abs(res - avg);
		res = mix(avg, res, greaterThan(diff, vec3(float(THRESHOLD) / float(it))));
	}
	vec3 noise = vec3(next(seed), next(seed), next(seed)) - 0.5;
	return vec4(res + noise * float(GRAIN), c.a);
}
