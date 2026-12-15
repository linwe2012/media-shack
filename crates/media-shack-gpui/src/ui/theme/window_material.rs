//! AppKit availability, not the SDK used to build the binary, determines
//! which material the settings panel and renderer can actually use.

#[cfg(any(target_os = "macos", test))]
fn class_on_supported_os<T>(major: isize, lookup: impl FnOnce() -> Option<T>) -> Option<T> {
    if major >= 26 {
        lookup()
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
pub(super) fn liquid_glass_class() -> Option<&'static objc2::runtime::AnyClass> {
    use objc2::runtime::AnyClass;
    use objc2_foundation::NSProcessInfo;
    let version = NSProcessInfo::processInfo().operatingSystemVersion();
    class_on_supported_os(version.majorVersion, || AnyClass::get(c"NSGlassEffectView"))
}

#[derive(Clone, Copy)]
pub(crate) struct WindowMaterials {
    windows: bool,
    liquid_glass: bool,
}

impl WindowMaterials {
    pub(crate) fn current() -> Self {
        #[cfg(target_os = "macos")]
        let liquid_glass = liquid_glass_class().is_some();
        #[cfg(not(target_os = "macos"))]
        let liquid_glass = false;
        Self {
            windows: cfg!(target_os = "windows"),
            liquid_glass,
        }
    }

    pub(crate) fn options(self) -> &'static [(&'static str, &'static str)] {
        if self.windows {
            &[("opaque", "Opaque"), ("blur", "Acrylic"), ("mica", "Mica")]
        } else if self.liquid_glass {
            &[
                ("opaque", "Opaque"),
                ("blur", "Classic Blur"),
                ("liquid_glass", "Liquid Glass (26+)"),
            ]
        } else {
            &[("opaque", "Opaque"), ("blur", "Classic Blur")]
        }
    }

    pub(crate) fn effective(self, requested: &str) -> &str {
        if requested == "liquid_glass" && !self.liquid_glass {
            "blur"
        } else {
            requested
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{class_on_supported_os, WindowMaterials};

    #[test]
    fn glass_requires_both_macos_26_and_the_native_class() {
        for (major, present, allowed) in [
            (15, true, false),
            (26, false, false),
            (26, true, true),
            (27, true, true),
        ] {
            let class = class_on_supported_os(major, || {
                assert!(major >= 26, "do not look up the class on older macOS");
                present.then_some(())
            });
            let caps = WindowMaterials {
                windows: false,
                liquid_glass: class.is_some(),
            };
            assert_eq!(
                caps.options().iter().any(|o| o.0 == "liquid_glass"),
                allowed
            );
            assert_eq!(
                caps.effective("liquid_glass"),
                if allowed { "liquid_glass" } else { "blur" }
            );
            assert!(caps.options().contains(&("blur", "Classic Blur")));
            assert_eq!(caps.effective("blur"), "blur");
            assert_eq!(caps.effective("opaque"), "opaque");
        }
    }

    #[test]
    fn windows_materials_and_non_mac_fallback_are_unchanged() {
        let windows = WindowMaterials {
            windows: true,
            liquid_glass: false,
        };
        assert_eq!(
            windows.options(),
            &[("opaque", "Opaque"), ("blur", "Acrylic"), ("mica", "Mica")]
        );
        assert_eq!(windows.effective("mica"), "mica");
        #[cfg(not(target_os = "macos"))]
        {
            let active = WindowMaterials::current();
            assert!(!active.options().iter().any(|o| o.0 == "liquid_glass"));
            assert_eq!(active.effective("liquid_glass"), "blur");
        }
    }
}
