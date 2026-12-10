//! A helper program that holds the screen on while it runs.

use std::process::{Child, Command, Stdio};

use super::Inhibitor;

/// A helper program that holds the screen on while it runs.
#[derive(Debug)]
pub(super) struct Helper {
    program: &'static str,
    args: Vec<String>,
    child: Option<Child>,
}

impl Helper {
    pub(super) fn new(program: &'static str, args: &[&str]) -> Self {
        Self {
            program,
            args: args.iter().map(|&a| a.to_owned()).collect(),
            child: None,
        }
    }
}

impl Inhibitor for Helper {
    fn hold(&mut self) -> Result<(), String> {
        if self.child.is_some() {
            return Ok(());
        }
        let child = Command::new(self.program)
            .args(&self.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", self.program))?;
        self.child = Some(child);
        Ok(())
    }

    fn release(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        // It may have ended already (stopped from outside): nothing to stop.
        if let Ok(None) = child.try_wait()
            && let Err(e) = child.kill()
        {
            log::warn!("keep awake: cannot stop {}: {e}", self.program);
        }
        if let Err(e) = child.wait() {
            log::warn!("keep awake: {} did not end: {e}", self.program);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_helper_runs_until_released() {
        // `sleep` stands in for the system's helper.
        let mut helper = Helper::new("sleep", &["30"]);
        helper.hold().unwrap();
        helper.hold().unwrap();
        let child = helper.child.as_mut().expect("running");
        assert!(matches!(child.try_wait(), Ok(None)), "still running");
        helper.release();
        assert!(helper.child.is_none());
        let mut missing = Helper::new("no-such-helper-program", &[]);
        assert!(
            missing
                .hold()
                .unwrap_err()
                .contains("no-such-helper-program")
        );
    }
}
