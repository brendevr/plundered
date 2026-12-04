use std::ffi::OsStr;
use std::io::Read;
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Output, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

pub const STOPPED_MESSAGE: &str = "Download was stopped";

pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

pub struct TrackedChild {
    child: Child,
    #[cfg(windows)]
    job: Option<job::JobObject>,
}

impl TrackedChild {
    pub fn spawn(command: &mut Command) -> std::io::Result<Self> {
        let child = command.spawn()?;
        Ok(Self {
            #[cfg(windows)]
            job: job::JobObject::containing(&child),
            child,
        })
    }

    pub fn child_mut(&mut self) -> &mut Child {
        &mut self.child
    }

    pub fn kill(&mut self) {
        #[cfg(windows)]
        if let Some(job) = &self.job {
            job.terminate();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    pub fn wait(&mut self) -> std::io::Result<ExitStatus> {
        self.child.wait()
    }

    pub fn wait_with_output(self) -> std::io::Result<Output> {
        let Self { child, .. } = self;
        child.wait_with_output()
    }
}

#[derive(Default)]
pub struct ProcessSlot {
    child: Mutex<Option<TrackedChild>>,
    stopped: AtomicBool,
}

impl ProcessSlot {
    pub fn spawn(
        &self,
        command: &mut Command,
    ) -> Result<(Option<ChildStdout>, Option<ChildStderr>), String> {
        let mut slot = self.child.lock().unwrap();
        if self.stopped.load(Ordering::SeqCst) {
            return Err(STOPPED_MESSAGE.into());
        }
        let program = command.get_program().to_string_lossy().to_string();
        let mut child = TrackedChild::spawn(command)
            .map_err(|error| format!("Could not run {program}: {error}"))?;
        let pipes = (
            child.child_mut().stdout.take(),
            child.child_mut().stderr.take(),
        );
        *slot = Some(child);
        Ok(pipes)
    }

    pub fn wait(&self) -> Result<ExitStatus, String> {
        let mut slot = self.child.lock().unwrap();
        let status = match slot.take() {
            Some(mut child) => child.wait().map_err(|error| error.to_string())?,
            None => return Err(STOPPED_MESSAGE.into()),
        };
        if self.stopped.load(Ordering::SeqCst) {
            return Err(STOPPED_MESSAGE.into());
        }
        Ok(status)
    }

    pub fn run(&self, command: &mut Command) -> Result<(), String> {
        command.stdout(Stdio::null()).stderr(Stdio::piped());
        let (_, stderr) = self.spawn(command)?;
        let mut error_output = String::new();
        if let Some(mut stderr) = stderr {
            let _ = stderr.read_to_string(&mut error_output);
        }
        let status = self.wait()?;
        if status.success() {
            return Ok(());
        }
        let last_line = error_output
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("no error output")
            .trim()
            .to_string();
        Err(format!("{status}: {last_line}"))
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(mut child) = self.child.lock().unwrap().take() {
            child.kill();
        }
    }
}

#[cfg(windows)]
mod job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };

    pub struct JobObject {
        handle: HANDLE,
    }

    unsafe impl Send for JobObject {}

    impl JobObject {
        pub fn containing(child: &Child) -> Option<Self> {
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return None;
                }
                let job = Self { handle };
                let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let configured = SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ) != 0;
                let assigned = configured
                    && AssignProcessToJobObject(handle, child.as_raw_handle() as HANDLE) != 0;
                assigned.then_some(job)
            }
        }

        pub fn terminate(&self) {
            unsafe {
                TerminateJobObject(self.handle, 1);
            }
        }
    }

    impl Drop for JobObject {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}
