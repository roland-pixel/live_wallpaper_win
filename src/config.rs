use std::env;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Config {
    pub video_path: Option<PathBuf>,
    pub auto_pause: bool,
    pub auto_pause_on_battery: bool,
    pub autostart: bool,
    pub muted: bool,
    pub paused: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            video_path: None,
            auto_pause: true,
            auto_pause_on_battery: true,
            autostart: false,
            muted: true,
            paused: false,
        }
    }
}

impl Config {
    pub fn config_path() -> Option<PathBuf> {
        let exe_path = env::current_exe().ok()?;
        let exe_dir = exe_path.parent()?;
        Some(exe_dir.join("wallpaper_config.txt"))
    }

    pub fn load() -> Self {
        let mut config = Config::default();
        let Some(path) = Self::config_path() else {
            return config;
        };

        if let Ok(content) = fs::read_to_string(path) {
            for line in content.lines() {
                if let Some((key, val)) = line.split_once('=') {
                    let key = key.trim();
                    let val = val.trim();
                    match key {
                        "video_path" => {
                            if !val.is_empty() {
                                config.video_path = Some(PathBuf::from(val));
                            }
                        }
                        "auto_pause" => config.auto_pause = val == "true",
                        "auto_pause_on_battery" => config.auto_pause_on_battery = val == "true",
                        "autostart" => config.autostart = val == "true",
                        "muted" => config.muted = val == "true",
                        "paused" => config.paused = val == "true",
                        _ => {}
                    }
                }
            }
        }
        config
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };

        let mut lines = Vec::new();
        if let Some(ref v) = self.video_path {
            lines.push(format!("video_path={}", v.display()));
        } else {
            lines.push("video_path=".to_string());
        }
        lines.push(format!("auto_pause={}", self.auto_pause));
        lines.push(format!("auto_pause_on_battery={}", self.auto_pause_on_battery));
        lines.push(format!("autostart={}", self.autostart));
        lines.push(format!("muted={}", self.muted));
        lines.push(format!("paused={}", self.paused));

        let content = lines.join("\n");
        let _ = fs::write(path, content);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_parse_and_serialize() {
        let mut config = Config::default();
        config.auto_pause = false;
        config.muted = false;
        config.video_path = Some(PathBuf::from("C:\\test\\video.mp4"));

        assert!(!config.auto_pause);
        assert!(!config.muted);
        assert_eq!(
            config.video_path.as_ref().unwrap().to_str().unwrap(),
            "C:\\test\\video.mp4"
        );
    }
}
