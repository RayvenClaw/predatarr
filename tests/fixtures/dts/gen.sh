#!/bin/sh
# Test streams for the DTS core decoder (src/codec/dts) and ffmpeg's own decode of each (<name>.s16, 16-bit
# little-endian, ffmpeg's channel order: L R C LFE Ls Rs). Made with ffmpeg's experimental dca encoder in a
# throwaway container:
#   docker run --rm --network none -u 0:0 -v $PWD/tests/fixtures/dts:/o:Z --entrypoint sh \
#     predatarr-e2e-media:local /o/gen.sh
# The signal has sweeps, noise bursts and clicks, and a different tone in each channel.
set -eu
cd /o
tone() { # <channel>
	echo "0.3*sin(2*PI*(200+$1*170+600*t)*t)+0.2*(random($1)-0.5)*lt(mod(t+$1*0.01,0.13),0.03)+0.4*if(lt(mod(t,0.09),0.0004),1,0)"
}
seconds=0.15
make() { # <name> <rate> <layout> <channels> <encoder args...>
	name=$1
	rate=$2
	layout=$3
	n=$4
	shift 4
	expr=$(tone 0)
	i=1
	while [ "$i" -lt "$n" ]; do
		if [ "$n" -eq 6 ] && [ "$i" -eq 3 ]; then
			expr="$expr|0.5*sin(2*PI*55*t)"
		else
			expr="$expr|$(tone $i)"
		fi
		i=$((i + 1))
	done
	ffmpeg -v error -y -f lavfi -i "aevalsrc='$expr':s=$rate:d=$seconds:c=$layout" "$@" -strict -2 -c:a dca -f dts "$name.dts"
	ffmpeg -v error -y -f dts -i "$name.dts" -f s16le -c:a pcm_s16le "$name.s16"
}
make st48 48000 stereo 2
make st44 44100 stereo 2
make st48_768 48000 stereo 2 -b:a 768k
make s51_48 48000 '5.1(side)' 6
make s51_44 44100 '5.1(side)' 6
make s51_48_768 48000 '5.1(side)' 6 -b:a 768k
make s50_48 48000 '5.0(side)' 5
# With ADPCM, and longer than the frames a segment decodes before its own (LEAD_FRAMES in src/remux/audioconv.rs).
seconds=0.4
make adpcm 48000 stereo 2 -b:a 768k -dca_adpcm 1
ls -l
