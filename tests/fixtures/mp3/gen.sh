#!/bin/sh
# Test streams for the MP3 decoder (src/codec/mp3) and ffmpeg's own decode of each (<name>.s16, 16-bit
# little-endian, the stream's channels and rate). Made with ffmpeg's libmp3lame in a throwaway container:
#   docker run --rm --network none -u 0:0 -v $PWD/tests/fixtures/mp3:/o:Z --entrypoint sh \
#     predatarr-e2e-media:local /o/gen.sh
# The signal has a sweep, noise bursts (short blocks), clicks (transients) and a different tone in
# each channel, so every block type, the bit reservoir and both stereo modes get used.
set -eu
cd /o
signal() { # <rate> <seconds>
	echo "aevalsrc='0.35*sin(2*PI*(300+900*t)*t)+0.25*sin(2*PI*3100*t)*lt(mod(t,0.11),0.025)+0.4*if(lt(mod(t,0.09),0.0004),1,0)|0.3*sin(2*PI*(500+400*t)*t)+0.3*(random(0)-0.5)*lt(mod(t,0.13),0.03)+0.4*if(lt(mod(t,0.07),0.0004),1,0)':s=$1:d=$2:c=stereo"
}
make() { # <name> <input rate> <extra encoder args...>
	name=$1
	rate=$2
	shift 2
	ffmpeg -v error -y -f lavfi -i "$(signal "$rate" 0.45)" "$@" -write_xing 0 -id3v2_version 0 -c:a libmp3lame "$name.mp3"
	ffmpeg -v error -y -i "$name.mp3" -f s16le -c:a pcm_s16le "$name.s16"
}
make m1_44k_joint 44100 -b:a 128k -joint_stereo 1
make m1_44k_stereo 44100 -b:a 160k -joint_stereo 0
make m1_44k_mono 44100 -ac 1 -b:a 96k
make m1_48k_joint 48000 -b:a 192k -joint_stereo 1
make m1_32k_joint 32000 -b:a 96k -joint_stereo 1
make m1_44k_vbr 44100 -q:a 2
make m1_44k_320 44100 -b:a 320k
make m2_22k_stereo 22050 -b:a 64k
make m2_24k_mono 24000 -ac 1 -b:a 32k
make m2_16k_mono 16000 -ac 1 -b:a 24k
make m25_8k_mono 8000 -ac 1 -b:a 16k
ls -l

# Intensity stereo, which LAME never writes: the intensity bit set in the header of every joint stereo
# frame of a stream, so that both decoders read the same bits as "right channel above a bound = intensity
# positions" (what comes out is not music, but the two must agree).
patch_intensity() { # <in> <out>
	src=$1
	dst=$2
	cp "$src" "$dst"
	size=$(wc -c <"$src")
	off=0
	while [ "$off" -lt "$size" ]; do
		set -- $(od -An -tu1 -j "$off" -N4 "$src")
		b2=$3
		b3=$4
		idx=$((b2 / 16))
		kbps=$(echo 0 32 40 48 56 64 80 96 112 128 160 192 224 256 320 | cut -d' ' -f$((idx + 1)))
		rate=$(echo 44100 48000 32000 | cut -d' ' -f$((((b2 / 4) % 4) + 1)))
		len=$((144 * kbps * 1000 / rate + (b2 / 2) % 2))
		if [ $((b3 / 64)) -eq 1 ]; then
			printf "\\$(printf '%03o' $((b3 | 16)))" | dd of="$dst" bs=1 seek=$((off + 3)) conv=notrunc 2>/dev/null
		fi
		off=$((off + len))
	done
}
patch_intensity m1_44k_joint.mp3 m1_44k_intensity.mp3
patch_intensity m1_48k_joint.mp3 m1_48k_intensity.mp3
for n in m1_44k_intensity m1_48k_intensity; do
	ffmpeg -v error -y -i "$n.mp3" -f s16le -c:a pcm_s16le "$n.s16"
done
ls -l *intensity*
