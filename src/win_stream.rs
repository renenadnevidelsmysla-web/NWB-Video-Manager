// The Windows Video2X package rejects a suffix on a pipe descriptor.
// A local named pipe can carry the format suffix required for muxer selection.
use std::{ffi::c_void,fs::File,io,os::windows::io::{AsRawHandle,FromRawHandle},
    process::Child,ptr,sync::atomic::{AtomicBool,Ordering},time::Duration};

#[link(name="kernel32")]
unsafe extern "system" {
    fn CreateNamedPipeW(name:*const u16,access:u32,mode:u32,instances:u32,
        out_size:u32,in_size:u32,timeout:u32,attrs:*mut c_void)->*mut c_void;
    fn ConnectNamedPipe(pipe:*mut c_void,overlapped:*mut c_void)->i32;
    fn SetNamedPipeHandleState(pipe:*mut c_void,mode:*const u32,max:*mut u32,timeout:*mut u32)->i32;
}

pub struct Channel {pub path:String, reader:File}
impl Channel {
    pub fn new(extension:&str)->io::Result<Self>{
        let path=format!(r"\\.\pipe\nwb-{}.{extension}",uuid::Uuid::new_v4());
        let name:Vec<u16>=path.encode_utf16().chain([0]).collect();
        // Duplex for write-attribute access for SetNamedPipeHandleState, first instance only, byte mode, nonblocking, reject remote clients.
        let handle=unsafe{CreateNamedPipeW(name.as_ptr(),3|0x80000,1|8,1,0,262144,0,ptr::null_mut())};
        if handle as isize == -1{return Err(io::Error::last_os_error());}
        Ok(Self{path,reader:unsafe{File::from_raw_handle(handle)}})
    }
    pub fn connect(self,child:&mut Child,cancel:&AtomicBool)->anyhow::Result<File>{
        let handle=self.reader.as_raw_handle();
        let start=std::time::Instant::now();
        loop {
            anyhow::ensure!(!cancel.load(Ordering::Relaxed),"Cancelled");
            if self.path.ends_with(".y4m") && start.elapsed() >= Duration::from_secs(90) {
                anyhow::bail!("Video2X parallel startup timed out");
            }
            if unsafe{ConnectNamedPipe(handle,ptr::null_mut())} != 0 {break}
            let e=io::Error::last_os_error();
            match e.raw_os_error(){
                Some(535)=>break, // ERROR_PIPE_CONNECTED
                Some(536)=>{}, // ERROR_PIPE_LISTENING
                // The client closed after writing. Buffered data is still readable.
                Some(232)=>break,
                _=>return Err(e.into())
            }
            if let Some(status)=child.try_wait()? {
                if status.success(){break}
                anyhow::bail!("Video2X exited before opening the stream ({status})")
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // Blocking reads from here on. Hand ownership to the next process.
        if unsafe{SetNamedPipeHandleState(handle,&0,ptr::null_mut(),ptr::null_mut())}==0{
            anyhow::bail!("SetNamedPipeHandleState: {}",io::Error::last_os_error());
        }
        Ok(self.reader)
    }
}
