from pathlib import Path
import shutil,sys,subprocess,zipfile
folder=Path(__file__).resolve().parent
payload=folder/'payload'
shutil.copytree(sys.argv[1],payload)
for f in ['nwb-video.exe','ffmpeg.exe','ffprobe.exe','licenses']:
 assert (payload/f).exists()
for language in ('EN','RU'):
 guide=folder.parent/f'README_{language}.md'
 shutil.copyfile(guide,payload/guide.name)
 (payload/f'README_{language}.txt').write_text(guide.read_text(encoding="utf-8-sig"),encoding="utf-8-sig")
files=sorted(payload.rglob('*'),reverse=True)
with (folder/'remove.nsh').open('w',encoding='utf-8-sig') as m:
 for f in files:
  path=str(f.relative_to(payload)).replace('/','\\')
  assert not any(c in path for c in '"$*?\n\r')
  print('Delete' if f.is_file() else 'RMDir',f'"$INSTDIR\\{path}"',file=m)
subprocess.run(['makensis','windows.nsi'],cwd=folder,check=True)
with zipfile.ZipFile(folder/'NWB_VIDEO_12_0_6_Portable_x64.zip','w',zipfile.ZIP_DEFLATED) as z:
 for f in files:
  if f.is_file(): z.write(f,Path('NWB VIDEO')/f.relative_to(payload))
