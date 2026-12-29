//! Only display a platform mark when the SSH monitor supplied an OS name.
//! A hostname, login, session title or IP address is not evidence of an OS.
use super::*;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform {
    Ubuntu,
    CentOS,
    Debian,
    Fedora,
    RedHat,
    Windows,
    Linux,
}

impl Platform {
    fn from_report(os: &str) -> Option<Self> {
        let os = os.to_ascii_lowercase();
        if os.contains("ubuntu") {
            Some(Self::Ubuntu)
        } else if os.contains("centos") {
            Some(Self::CentOS)
        } else if os.contains("debian") {
            Some(Self::Debian)
        } else if os.contains("fedora") {
            Some(Self::Fedora)
        } else if os.contains("red hat") {
            Some(Self::RedHat)
        } else if os.contains("windows") {
            Some(Self::Windows)
        } else if os.contains("linux") {
            Some(Self::Linux)
        } else {
            None
        }
    }

    fn pixels(self) -> Option<&'static rune::Pixels> {
        macro_rules! logo {
            ($file:literal) => {{
                static PIXELS: OnceLock<Option<rune::Pixels>> = OnceLock::new();
                PIXELS
                    .get_or_init(|| {
                        let svg =
                            include_bytes!(concat!("../../../assets/devicon/", $file, ".svg"));
                        let (w, h, rgba) = rune::image::svg_rgba(svg, 64).ok()?;
                        Some(rune::Pixels::from_rgba(w, h, rgba))
                    })
                    .as_ref()
            }};
        }
        match self {
            Self::Ubuntu => logo!("ubuntu-plain"),
            Self::CentOS => logo!("centos-original"),
            Self::Debian => logo!("debian-original"),
            Self::Fedora => logo!("fedora-original"),
            Self::RedHat => logo!("redhat-original"),
            Self::Windows => logo!("windows11-original"),
            Self::Linux => logo!("linux-original"),
        }
    }
}

pub(super) fn badge(os: &str) -> Option<El> {
    let platform = Platform::from_report(os)?;
    let mark = platform.pixels()?;
    let word = match platform {
        Platform::CentOS => Some("CentOS"),
        Platform::Ubuntu => Some("ubuntu"),
        _ => None,
    };
    let side = if word.is_some() { 18. } else { 21. };
    Some(
        col()
            .size(26., 26.)
            .radius(1.)
            .center()
            .fill(Color::srgb(0xfafafa))
            .child(el().size(side, side).pixels(mark))
            .children(word.map(|word| {
                text(word)
                    .font(TextStyle::new(6.4, 550.).lh(6.8))
                    .color(Color::BLACK)
            })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reported_platform_marks_decode_without_external_files() {
        assert!(Platform::from_report("Unknown").is_none());
        for os in [
            "Ubuntu 24.04",
            "CentOS Stream",
            "Debian GNU/Linux",
            "Fedora",
            "Red Hat Enterprise Linux",
            "Windows",
            "Linux",
        ] {
            assert!(badge(os).is_some(), "cannot render {os}");
        }
    }
}
