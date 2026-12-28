//! Persistent panel settings. The streaming worker takes a copy at negotiation.
use psvrp_protocol::VideoLayout;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub fn persist(value: &impl Serialize, path: &Path) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let temp = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut out = fs::File::create_new(&temp)?;
    let result = (|| {
        out.write_all(&serde_json::to_vec_pretty(value)?)?;
        out.sync_all()?;
        drop(out);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub share_inputs: bool,
    #[serde(default)]
    pub openxr_rotation: bool,
    #[serde(default)]
    pub peripheral_vrs: bool,
}

impl Preferences {
    pub fn load(path: &Path) -> Self {
        match fs::read(path).and_then(|bytes| Ok(serde_json::from_slice(&bytes)?)) {
            Ok(saved) => saved,
            Err(err) => {
                if err.kind() != io::ErrorKind::NotFound {
                    eprintln!("cannot load preferences, using defaults: {err}");
                }
                Self::default()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Video {
    /// Retained for IPC and video-v1.json compatibility. VID4 controls
    /// render size and density as one fixed AADT profile.
    pub scale: u16,
    pub foveated: bool,
    #[serde(default)]
    pub quad_views: bool,
    #[serde(default)]
    pub legend_plus: bool,
    pub outer: u16,
    pub inner: u16,
    pub preset: u16,
    pub mbps: u16,
}

impl Default for Video {
    fn default() -> Self {
        Self {
            scale: 200,
            foveated: true,
            quad_views: false,
            legend_plus: true,
            outer: 40,
            inner: 100,
            preset: 1,
            mbps: 600,
        }
    }
}

impl Video {
    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        Self::decode(&bytes)
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        // Discard retired fields only on disk, leaving the IPC schema strict.
        let mut stored: serde_json::Value = serde_json::from_slice(bytes)?;
        if let Some(fields) = stored.as_object_mut() {
            fields.remove("eye_tracking");
            fields.remove("openvr_gaze");
            fields.remove("quad_rules");
            fields.remove("narrow_focus");
        }
        let mut video: Self = serde_json::from_value(stored)?;
        if !video.legend_plus {
            // Keep the user's total link budget when upgrading older HEVC
            // profiles. This conversion never writes back on startup.
            if !(10..=500).contains(&video.mbps) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid legacy bitrate",
                ));
            }
            video = Self {
                mbps: video.mbps.max(20),
                ..Self::default()
            };
        }
        video.layout()?;
        Ok(video)
    }

    pub fn layout(&self) -> io::Result<VideoLayout> {
        let profile = Self {
            mbps: self.mbps,
            ..Self::default()
        };
        if !(20..=1000).contains(&self.mbps) || *self != profile {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "VID4 需要普通双眼、固定 AADT、P1 和 20–1000 Mbps。",
            ));
        }
        // Keep the benchmark canvas fixed for the entire process, including
        // reconnects. It is not a panel mode or a persisted setting.
        static SQUARE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
            std::env::var_os("PSVRP_TEST_AADT_SQUARE").as_deref() == Some(std::ffi::OsStr::new("1"))
        });
        Ok(if *SQUARE {
            VideoLayout::AADT_SQUARE
        } else {
            VideoLayout::LEGEND_PLUS
        })
    }

    #[cfg(windows)]
    pub fn config(&self) -> io::Result<psvrp_channel::Config> {
        let v = self.layout()?;
        let h = v.hello()?;
        Ok(psvrp_channel::Config {
            eye_tracking: true,
            openvr_gaze: true,
            narrow_focus: v.narrow_focus,
            legend_plus: v.legend_plus,
            render: [v.render_width.into(), v.render_height.into()],
            coded: [h.width.into(), h.height.into()],
            density: [v.inner.into(), v.outer.into()],
            preset: self.preset.into(),
            mbps: self.mbps.into(),
            fps: h.fps.into(),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aadt_is_the_default_and_roundtrips() -> io::Result<()> {
        let v = Video::default();
        let layout = v.layout()?;
        assert!(layout.legend_plus && !layout.narrow_focus);
        assert_eq!((v.mbps, v.preset), (600, 1));
        assert_eq!((layout.render_width, layout.render_height), (5184, 5184));
        assert_eq!((layout.inner, layout.outer), (1000, 400));
        assert_eq!(Video::decode(&serde_json::to_vec(&v)?)?, v);
        let expected_height = if std::env::var("PSVRP_TEST_AADT_SQUARE").as_deref() == Ok("1") {
            2176
        } else {
            3136
        };
        let hello = layout.hello()?;
        assert_eq!((hello.width, hello.height), (2176, expected_height));
        #[cfg(windows)]
        {
            let config = v.config()?;
            assert!(
                config.legend_plus
                    && !config.narrow_focus
                    && config.eye_tracking
                    && config.openvr_gaze
            );
            assert_eq!(config.render, [5184, 5184]);
            assert_eq!(config.coded, [2176, u32::from(expected_height)]);
            assert_eq!(config.density, [1000, 400]);
            assert_eq!((config.preset, config.mbps, config.fps), (1, 600, 90));
        }
        Ok(())
    }

    #[test]
    fn migration_keeps_the_total_bitrate_and_retires_all_legacy_layouts() -> io::Result<()> {
        for (foveated, quad_views) in [(false, false), (true, true), (true, false)] {
            let mut stored = serde_json::json!({"foveated":foveated,"scale":115,"inner":87,"outer":42,"preset":3,"mbps":120});
            assert_eq!(
                Video::decode(&serde_json::to_vec(&stored)?)?,
                Video {
                    mbps: 120,
                    ..Video::default()
                }
            );
            stored["quad_views"] = quad_views.into();
            stored["eye_tracking"] = false.into();
            stored["openvr_gaze"] = false.into();
            stored["narrow_focus"] = true.into();
            stored["quad_rules"] = serde_json::json!([{"exe":"Game.exe","mode":"off"}]);
            for mbps in [10u16, 19, 20, 427, 500] {
                stored["mbps"] = mbps.into();
                assert_eq!(
                    Video::decode(&serde_json::to_vec(&stored)?)?,
                    Video {
                        mbps: mbps.max(20),
                        ..Video::default()
                    }
                );
                // Retired fields are stripped on disk only.
                assert!(serde_json::from_value::<Video>(stored.clone()).is_err());
            }
            for invalid in [0, 501] {
                stored["mbps"] = invalid.into();
                assert!(Video::decode(&serde_json::to_vec(&stored)?).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn panel_only_allows_bitrate_changes() {
        let v = Video::default();
        for mbps in [20, 500, 600, 1000] {
            assert!(Video { mbps, ..v }.layout().is_ok());
        }
        for invalid in [
            Video {
                foveated: false,
                ..v
            },
            Video {
                quad_views: true,
                ..v
            },
            Video { scale: 100, ..v },
            Video {
                legend_plus: false,
                ..v
            },
            Video { inner: 99, ..v },
            Video { outer: 41, ..v },
            Video { preset: 3, ..v },
            Video { mbps: 19, ..v },
            Video { mbps: 1001, ..v },
        ] {
            assert!(invalid.layout().is_err());
        }
    }
}
