//! Whether a newer version of W10Wheel has been released: asked only when the user presses the
//! button of the About page. Nothing is downloaded, and nothing is sent but the request (not the
//! version in use).

use std::ffi::c_void;
use std::fmt;
use std::io;
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_URL, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle,
    WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpQueryOption,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};
use windows_sys::core::w;

use crate::locale::LATEST_RELEASE_URL;

/// The time limit of a check
pub const TIMEOUT: Duration = Duration::from_secs(10);

const GITHUB: &str = "https://github.com";
const HTTP_OK: u32 = 200;

/// major, minor, patch: compared as numbers (2.9.0 is before 2.23.0)
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u32, u32, u32);

impl Version {
    /// The version of this W10Wheel
    pub fn current() -> Option<Self> {
        Self::parse(env!("CARGO_PKG_VERSION"))
    }

    /// X.Y.Z only, of the digits 0-9 (parse::<u32> also takes +2)
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let mut numbers = text.split('.').map(|part| {
            let is_number = part.bytes().all(|b| b.is_ascii_digit());
            part.parse().ok().filter(|_| is_number)
        });
        let version = Self(numbers.next()??, numbers.next()??, numbers.next()??);
        numbers.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// What a check has come to, its text made as it is shown (in the language of then)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateState {
    #[default]
    NotChecked,
    Checking,
    /// The version in use is the latest, or newer (e.g. not released yet)
    NoNewer,
    Newer(Version),
    /// Why is not told (e.g. no connection): the page of the release can be opened instead
    Failed,
}

impl UpdateState {
    /// latest: as fetch_latest gives it (None: it could not be read)
    pub fn of(current: Option<Version>, latest: Option<Version>) -> Self {
        match (current, latest) {
            (Some(current), Some(latest)) if latest > current => Self::Newer(latest),
            (Some(_), Some(_)) => Self::NoNewer,
            _ => Self::Failed,
        }
    }
}

/// The version of a release from the answer to releases/latest, where its redirections ended: its
/// page, /<owner>/<repository>/releases/tag/vX.Y.Z (/releases if there is no release). The status
/// too: the address of a missing page (404) has the same form. The owner and the repository are not
/// compared: GitHub redirects a renamed repository to its new name.
fn released_version(status: u32, url: &str) -> Option<Version> {
    if status != HTTP_OK {
        return None;
    }
    let path = url.strip_prefix(GITHUB)?.split(['?', '#']).next()?;
    match path.split('/').collect::<Vec<_>>()[..] {
        ["", owner, repository, "releases", "tag", tag] if !owner.is_empty() && !repository.is_empty() => {
            Version::parse(tag.strip_prefix('v')?)
        }
        _ => None,
    }
}

/// The version of the latest release (not a draft or a pre-release), None if it could not be read.
/// Waits for the answer: not for the UI thread.
pub fn fetch_latest() -> Option<Version> {
    let (status, url) = head(LATEST_RELEASE_URL.strip_prefix(GITHUB)?).ok()?;
    released_version(status, &url)
}

struct Internet(*mut c_void);

impl Internet {
    fn new(handle: *mut c_void) -> io::Result<Self> {
        if handle.is_null() { Err(io::Error::last_os_error()) } else { Ok(Self(handle)) }
    }
}

impl Drop for Internet {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn check(result: windows_sys::core::BOOL) -> io::Result<()> {
    if result == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// The status and the address of the answer to a HEAD request of a page of GitHub, its redirections
/// followed (not from https to http). The proxy is that of the settings of Windows.
fn head(path: &str) -> io::Result<(u32, String)> {
    let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let timeout = TIMEOUT.as_millis() as i32;
    unsafe {
        // Without a name of the program (User-Agent)
        let session = Internet::new(WinHttpOpen(null(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        // Of each step, for the thread to end: the check as a whole is limited by its caller
        check(WinHttpSetTimeouts(session.0, timeout, timeout, timeout, timeout))?;
        let connection =
            Internet::new(WinHttpConnect(session.0, w!("github.com"), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = Internet::new(WinHttpOpenRequest(
            connection.0,
            w!("HEAD"),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        check(WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0))?;
        check(WinHttpReceiveResponse(request.0, null_mut()))?;

        let mut status = 0u32;
        let mut size = size_of::<u32>() as u32;
        check(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut size,
            null_mut(),
        ))?;
        // A longer address is an error: it is not that of a release
        let mut url = [0u16; 1024];
        let mut size = size_of_val(&url) as u32;
        check(WinHttpQueryOption(request.0, WINHTTP_OPTION_URL, url.as_mut_ptr().cast(), &mut size))?;
        let len = url.iter().position(|&c| c == 0).unwrap_or(url.len());
        Ok((status, String::from_utf16_lossy(&url[..len])))
    }
}

/// GitHub is never asked: the answers are given by the tests
#[cfg(test)]
mod tests {
    use super::*;

    const RELEASE: &str = "https://github.com/ykon/w10wheel.rs/releases/tag/";

    fn version_at(url: &str) -> Option<String> {
        released_version(200, url).map(|version| version.to_string())
    }

    #[test]
    fn the_version_is_read_from_the_address_of_the_release() {
        assert_eq!(version_at(&format!("{RELEASE}v2.23.0")).as_deref(), Some("2.23.0"));
        assert_eq!(version_at(&format!("{RELEASE}v02.24.0")).as_deref(), Some("2.24.0"));
        // A renamed repository: GitHub redirects to its new name
        assert_eq!(
            version_at("https://github.com/someone/wheel/releases/tag/v3.0.10").as_deref(),
            Some("3.0.10")
        );
    }

    #[test]
    fn another_address_has_no_version() {
        for url in [
            // No release, not redirected
            "https://github.com/ykon/w10wheel.rs/releases",
            "https://github.com/ykon/w10wheel.rs/releases/latest",
            // Not GitHub
            "https://example.com/ykon/w10wheel.rs/releases/tag/v2.24.0",
            "https://github.com.example.com/ykon/w10wheel.rs/releases/tag/v2.24.0",
            "http://github.com/ykon/w10wheel.rs/releases/tag/v2.24.0",
            "https://github.com:8443/ykon/w10wheel.rs/releases/tag/v2.24.0",
            // Not the whole path
            "https://github.com/login/ykon/w10wheel.rs/releases/tag/v2.24.0",
            "https://github.com/ykon/w10wheel.rs/releases/tag/v2.24.0/more",
            "https://github.com/login?return_to=/ykon/w10wheel.rs/releases/tag/v2.24.0",
            "https://github.com///releases/tag/v2.24.0",
            "",
        ] {
            assert_eq!(version_at(url), None, "{url}");
        }
    }

    #[test]
    fn another_form_of_the_tag_has_no_version() {
        for tag in [
            "", "v", "2.24.0", "v2.7", "v2.24.", "v2.24.0-beta", "v2.24.0.1", "v+2.24.0", "v2.24.99999999999",
        ] {
            assert_eq!(version_at(&format!("{RELEASE}{tag}")), None, "{tag}");
        }
    }

    #[test]
    fn an_error_has_no_version_also_at_the_address_of_a_release() {
        for status in [302, 403, 404, 500] {
            assert_eq!(released_version(status, &format!("{RELEASE}v2.24.0")), None, "{status}");
        }
    }

    #[test]
    fn the_versions_are_compared_as_numbers() {
        let state = |current, latest| UpdateState::of(Version::parse(current), Version::parse(latest));
        assert_eq!(state("2.9.0", "2.23.0"), UpdateState::Newer(Version(2, 23, 0)));
        assert_eq!(state("2.23.0", "2.23.1"), UpdateState::Newer(Version(2, 23, 1)));
        assert_eq!(state("2.23.0", "2.9.0"), UpdateState::NoNewer);
        assert_eq!(state("2.23.0", "2.23.0"), UpdateState::NoNewer);
        assert_eq!(UpdateState::of(Version::current(), None), UpdateState::Failed);
    }

    #[test]
    fn the_version_of_w10wheel_can_be_compared() {
        assert_eq!(Version::current().unwrap().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn the_page_of_the_latest_release_is_on_github() {
        assert!(LATEST_RELEASE_URL.strip_prefix(GITHUB).is_some_and(|path| path.starts_with('/')));
    }
}
