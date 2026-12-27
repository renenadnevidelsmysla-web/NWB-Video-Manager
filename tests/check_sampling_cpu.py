import os, subprocess as sp, json, tempfile
from pathlib import Path
F='ffmpeg'
def ff(*args): sp.run([F,'-hide_banner','-loglevel','error','-y',*map(str,args)],check=True)
def probe(p): return json.loads(sp.check_output(['ffprobe','-v','error','-show_entries','format=duration,size:stream=codec_type,width,height:stream_disposition=attached_pic','-of','json',p]))
def video(p):
    data=probe(p)
    return next(s for s in data['streams'] if s['codec_type']=='video' and not s.get('disposition',{}).get('attached_pic'))
old_cwd = os.getcwd()
with tempfile.TemporaryDirectory(prefix='nwb-v4-test-') as tmp:
    os.chdir(tmp)
    try:
        ff('-f','lavfi','-i','testsrc2=size=180x320:rate=10','-f','lavfi','-i','sine=frequency=440:sample_rate=48000','-f','lavfi','-i','sine=frequency=660:sample_rate=48000','-t','8','-map','0:v:0','-map','1:a','-map','2:a','-c:v','mpeg4','-g','60','-c:a','aac','main.mp4')
        ff('-f','lavfi','-i','testsrc2=size=320x180:rate=10','-t','2','-c:v','mpeg4','intro.mp4')
        ff('-ss','3','-i','main.mp4','-frames:v','1','-vf','scale=180:320,setsar=1','preview_selected.png')
        # Equivalent software path of the new per-segment estimate, with actual output resolution,
        # two audio streams, timeline-relative watermark, and separate cover.
        base='setpts=PTS-STARTPTS,scale=180:320:flags=lanczos,setsar=1,pad=180:320:(ow-iw)/2:(oh-ih)/2:color=black,fps=10,format=yuv420p,settb=AVTB'
        common=['-c:v:0','mpeg4','-pix_fmt:v:0','yuv420p','-r:v:0','10']
        audio=['-c:a:0','aac','-b:a:0','192k','-ac:a:0','1','-ar:a:0','48000','-c:a:1','aac','-b:a:1','192k','-ac:a:1','1','-ar:a:1','48000']
        sil=lambda i,t:f'anullsrc=channel_layout=mono:sample_rate=48000,atrim=0:{t},asetpts=PTS-STARTPTS[aout{i}]'
        prep=lambda i,t:f'[0:a:{i}]asetpts=PTS-STARTPTS,aresample=48000,aformat=sample_fmts=fltp:channel_layouts=mono,apad=whole_dur={t},atrim=0:{t}[aout{i}]'
        maps=['-map','[vout]','-map','[aout0]','-map','[aout1]']
        ff('-ss','2','-t','3','-i','main.mp4','-filter_complex',f"[0:V:0]{base}[v0];[v0]null[basev];[basev]setpts=PTS+60/TB[wm];[wm]drawtext=text=NWB:fontsize=16:fontcolor=white:enable='between(t,60,72)'[w];[w]setpts=PTS-STARTPTS,format=yuv420p[vout];{prep(0,3)};{prep(1,3)}",*maps,*common,*audio,'-t','3','-movflags','+faststart','sample_main.mp4')
        ff('-ss','0','-t','2','-i','intro.mp4','-filter_complex',f"[0:V:0]{base.replace('scale=180:320','scale=180:102')}[v0];[v0]null[basev];[basev]format=yuv420p[vout];{sil(0,2)};{sil(1,2)}",*maps,*common,*audio,'-t','2','sample_intro.mp4')
        ff('-loop','1','-framerate','10','-t','0.6','-i','preview_selected.png','-i','preview_selected.png','-filter_complex',f"[0:V:0]{base}[v0];[v0]null[basev];[basev]format=yuv420p[vout];{sil(0,0.6)};{sil(1,0.6)}",*maps,*common,*audio,'-map','1:v:0','-c:v:1','mjpeg','-pix_fmt:v:1','yuvj420p','-disposition:v:1','attached_pic','-strict','unofficial','sample_preview.mp4')
        ff('-ss','2','-t','3','-i','main.mp4','-filter_complex',f'[0:V:0]{base}[v0];[v0]null[basev];[basev]format=yuv420p[vout]','-map','[vout]','-map','0:a:0','-map','0:a:1','-c:a','copy',*common,'-ss','0','-t','3','copy_sample.mp4')
        for p,t in [('sample_main.mp4',3),('sample_intro.mp4',2),('sample_preview.mp4',0.6),('copy_sample.mp4',3)]:
            data=probe(p); v=video(p); assert (v['width'],v['height'])==(180,320)
            assert sum(s['codec_type']=='audio' for s in data['streams'])==2
            assert abs(float(data['format']['duration'])-t)<.3, (p,data)
            if p=='sample_preview.mp4': assert any(s.get('disposition',{}).get('attached_pic') for s in data['streams'])
            print(p,data['format'])
        print('CPU sample graph checks passed.')
    finally:
        os.chdir(old_cwd)
