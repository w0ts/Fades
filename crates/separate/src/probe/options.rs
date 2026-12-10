//! The probe's options: one `key=value` per line of the marker file.

use crate::quality::Quality;

/// Which units the Core ML provider may use, or the plain processor
/// provider as the baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Units {
    CpuAndGpu,
    CpuOnly,
    All,
    /// The runtime's own processor provider, no Core ML.
    OrtCpu,
}

impl Units {
    pub const fn name(self) -> &'static str {
        match self {
            Self::CpuAndGpu => "CPUAndGPU",
            Self::CpuOnly => "CPUOnly",
            Self::All => "All",
            Self::OrtCpu => "ORTCPU",
        }
    }
}

/// What a probe run does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub model: String,
    pub units: Units,
    pub windows: usize,
    pub threads: usize,
    pub from_memory: bool,
    /// Run although the device has under 6 GiB.
    pub force: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            model: Quality::Short.model_file().to_owned(),
            units: Units::CpuAndGpu,
            windows: 8,
            threads: 2,
            from_memory: false,
            force: false,
        }
    }
}

impl Options {
    /// The options in `text`; blank lines and `#` lines are skipped. The
    /// error names the first line that is not understood: a typo must not
    /// start a run that is not the one asked for.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut options = Self::default();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| format!("not key=value: {line:?}"))?;
            let (key, value) = (key.trim(), value.trim());
            let number = || {
                value
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| format!("{key} needs a positive number: {value:?}"))
            };
            let flag = || match value {
                "1" | "true" | "yes" => Ok(true),
                "0" | "false" | "no" => Ok(false),
                _ => Err(format!("{key} needs 0 or 1: {value:?}")),
            };
            match key {
                "model" => value.clone_into(&mut options.model),
                "units" => options.units = units(value)?,
                "windows" => options.windows = number()?,
                "threads" => options.threads = number()?,
                "from_memory" => options.from_memory = flag()?,
                "force" => options.force = flag()?,
                _ => return Err(format!("unknown option {key:?}")),
            }
        }
        Ok(options)
    }
}

fn units(value: &str) -> Result<Units, String> {
    match value.to_ascii_lowercase().as_str() {
        "cpuandgpu" => Ok(Units::CpuAndGpu),
        "cpuonly" => Ok(Units::CpuOnly),
        "all" => Ok(Units::All),
        "ortcpu" => Ok(Units::OrtCpu),
        _ => Err(format!(
            "units is CPUAndGPU, CPUOnly, All or ORTCPU: {value:?}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_marker_gives_the_defaults() {
        assert_eq!(Options::parse("").unwrap(), Options::default());
        assert_eq!(Options::default().windows, 8);
    }

    #[test]
    fn every_option_is_read() {
        let text = "# comment\nmodel=htdemucs_core.onnx\nunits = CPUOnly\nwindows=3\nthreads=4\nfrom_memory=1\nforce=1\n";
        let o = Options::parse(text).unwrap();
        assert_eq!(o.model, "htdemucs_core.onnx");
        assert_eq!(o.units, Units::CpuOnly);
        assert_eq!((o.windows, o.threads), (3, 4));
        assert!(o.from_memory && o.force);
    }

    #[test]
    fn a_line_that_is_not_understood_stops_the_run() {
        assert!(Options::parse("units=npu").is_err());
        assert!(Options::parse("windows=0").is_err());
        assert!(Options::parse("windows=x").is_err());
        assert!(Options::parse("force=2").is_err());
        assert!(Options::parse("colour=red").is_err());
        assert!(Options::parse("just words").is_err());
    }
}
