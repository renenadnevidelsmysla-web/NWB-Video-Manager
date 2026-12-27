# Sourceable manifest: output encoders and filters actually used by NWB.
# mpeg4 exists for CPU-only smoke tests, not offered in UI.
ENCODERS=(ass subrip mov_text hevc_nvenc av1_nvenc hevc_qsv av1_qsv hevc_amf av1_amf aac mjpeg png mpeg4 rawvideo pcm_s16le)
FILTERS=(afftdn amix alimiter loudnorm adelay crop cropdetect atempo ssim libvmaf hstack ass subtitles scale scale_cuda hwdownload format pad setsar setpts settb fps null concat drawtext transpose hflip vflip rotate anullsrc asetpts aresample aformat apad atrim anull volume trim asettb hwupload hwupload_cuda testsrc2 sine)
MUXERS=(srt ass matroska mp4 mov image2 null rawvideo pcm_s16le)
# No decoder/demuxer allowlist at configure time. These are minimum examples.
DECODER_CODECS=(ass subrip h264 hevc av1 mpeg4 mpeg2video vp8 vp9 prores mjpeg png aac mp3 ac3 eac3 alac flac opus vorbis pcm_s16le)
DEMUXERS=(ass srt mov mp4 matroska webm avi mpegts mpeg flv asf wav ogg image2)
