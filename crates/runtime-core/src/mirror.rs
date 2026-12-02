//! Where the Manager's downloads come from, and how to reach them through a proxy.
//!
//! Every Python dependency install in this crate runs `pip` with `--isolated` so a user's global
//! pip config cannot change what a Strata install pulls in. That safety has a cost: `pip` then
//! also ignores `PIP_INDEX_URL`, `PIP_PROXY` and `~/.pip/pip.conf`, so a machine that can only
//! reach PyPI through a mirror had no way to install at all — the six call sites below used to
//! hard-code `--index-url https://pypi.org/simple`.
//!
//! Measured from the headless rental box used for issue #3 (Ubuntu 24.04 pod in mainland China):
//! `pypi.org` completed TCP in 4.3 s then timed out the TLS request (`curl rc=28`);
//! `files.pythonhosted.org` connected but never sustained a download; `huggingface.co` was
//! unreachable (`http=000`, `rc=28`). The mirrors in [`PYPI_PRESETS`] connected in 0.12–0.33 s
//! from the same box, `hf-mirror.com` in 0.46 s and `github.com` in 0.31 s.
//!
//! The resolution order is: an explicit `STRATA_*` variable, then the tool's own standard
//! variable (which `--isolated` would otherwise drop), then the official upstream. Every helper
//! is pure over a lookup closure so it can be tested without mutating the process environment.
use std::{env, process::Command};

/// PyPI index presets, in the order the setup UI should list them.
///
/// Only indexes verified reachable from the test box are named first; the rest are the usual
/// mainland mirrors and are tried by the user, not by the Manager.
pub const PYPI_PRESETS: &[(&str, &str)] = &[
    ("official", "https://pypi.org/simple"),
    ("aliyun", "https://mirrors.aliyun.com/pypi/simple/"),
    ("tuna", "https://pypi.tuna.tsinghua.edu.cn/simple/"),
    ("huawei", "https://mirrors.huaweicloud.com/repository/pypi/simple/"),
    ("tencent", "https://mirrors.cloud.tencent.com/pypi/simple"),
    ("ustc", "https://pypi.mirrors.ustc.edu.cn/simple/"),
];

/// Hugging Face endpoint presets. `modelscope` is a separate `--source`, not an endpoint.
pub const HF_PRESETS: &[(&str, &str)] = &[
    ("official", "https://huggingface.co"),
    ("hf-mirror", "https://hf-mirror.com"),
];

pub const PYPI_OFFICIAL: &str = "https://pypi.org/simple";

fn env_text(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// A preset name (`aliyun`) or a URL becomes an index URL; anything else is `None`.
/// A name is matched case-insensitively, and an unknown name is rejected rather than passed to
/// pip, so a typo fails in the Manager instead of as a pip error three minutes later.
pub fn resolve_preset(value: &str, presets: &[(&str, &str)]) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if value.starts_with("http://") || value.starts_with("https://") {
        return Some(value.to_owned());
    }
    presets
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(value))
        .map(|(_, url)| (*url).to_owned())
}

/// A `host:port` or scheme-qualified proxy. A bare host gets `http://`, which is what pip and
/// curl expect for the local mixed-proxy setup (v2rayN etc. run an HTTP CONNECT proxy).
pub fn normalize_proxy(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if value.contains("://") {
        return Some(value.to_owned());
    }
    Some(format!("http://{value}"))
}

/// The proxy to route downloads through, if the operator configured one.
///
/// `STRATA_PROXY` wins so a proxy for the Manager does not have to be exported into every
/// service the Manager starts; then the standard variables in the order curl honours them.
pub fn proxy(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    ["STRATA_PROXY", "https_proxy", "HTTPS_PROXY", "http_proxy", "HTTP_PROXY", "all_proxy", "ALL_PROXY"]
        .iter()
        .find_map(|name| get(name))
        .and_then(|value| normalize_proxy(&value))
}

/// The PyPI index and proxy a `pip` run should use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipSource {
    pub index_url: String,
    pub proxy: Option<String>,
    /// Request timeout in seconds, when the operator raised it for a slow link.
    pub timeout: Option<u32>,
}

impl PipSource {
    /// Flags for the `pip install` command line. `--isolated` makes pip ignore the very
    /// environment these come from, so they must be passed explicitly.
    pub fn args(&self) -> Vec<String> {
        let mut args = vec!["--index-url".to_owned(), self.index_url.clone()];
        if let Some(proxy) = &self.proxy {
            args.extend(["--proxy".to_owned(), proxy.clone()]);
        }
        if let Some(timeout) = self.timeout {
            args.extend(["--timeout".to_owned(), timeout.to_string()]);
        }
        args
    }
}

/// Resolve from a lookup closure so tests need no environment.
///
/// `STRATA_PIP_INDEX_URL` (exact URL) beats `STRATA_PIP_MIRROR` (preset or URL) beats
/// `PIP_INDEX_URL` (the standard variable, honoured here precisely because `--isolated` drops it).
pub fn pip_source_with(get: impl Fn(&str) -> Option<String>) -> PipSource {
    let index_url = ["STRATA_PIP_INDEX_URL"]
        .iter()
        .find_map(|name| get(name))
        .or_else(|| get("STRATA_PIP_MIRROR").and_then(|name| resolve_preset(&name, PYPI_PRESETS)))
        .or_else(|| get("PIP_INDEX_URL"))
        .unwrap_or_else(|| PYPI_OFFICIAL.to_owned());
    let timeout = ["STRATA_PIP_TIMEOUT"]
        .iter()
        .find_map(|name| get(name))
        .and_then(|value| value.trim().parse::<u32>().ok())
        .filter(|value| (1..=600).contains(value));
    PipSource {
        index_url,
        proxy: proxy(&get),
        timeout,
    }
}

pub fn pip_source() -> PipSource {
    pip_source_with(|name| env_text(name))
}

/// The Hugging Face endpoint to offer when the user picks the mirror source.
///
/// `STRATA_HF_MIRROR` names a preset or URL; a plain `HF_ENDPOINT` that is already set is used
/// as-is, so an operator who exported the mirror globally gets it in the UI suggestion too.
pub fn hf_endpoint_with(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    get("STRATA_HF_MIRROR")
        .and_then(|name| resolve_preset(&name, HF_PRESETS))
        .or_else(|| get("HF_ENDPOINT"))
}

pub fn hf_endpoint() -> Option<String> {
    hf_endpoint_with(|name| env_text(name))
}

/// Point a child process at the configured proxy.
///
/// Only for processes the Manager runs itself (updater checks, release downloads). Model-serving
/// services deliberately do not get this: a proxy in a service environment can leak traffic the
/// user expects to stay local.
pub fn apply_proxy(command: &mut Command) {
    let Some(proxy) = proxy(|name| env_text(name)) else {
        return;
    };
    for key in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] {
        command.env(key, &proxy);
    }
}

/// Pass the resolved pip source to a `pip` invocation.
pub fn apply_pip_source(command: &mut Command) {
    command.args(pip_source().args());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        move |name: &str| map.get(name).cloned()
    }

    #[test]
    fn an_unconfigured_machine_still_installs_from_official_pypi() {
        let source = pip_source_with(env(&[]));
        assert_eq!(source.index_url, PYPI_OFFICIAL);
        assert_eq!(source.proxy, None);
        assert_eq!(source.timeout, None);
        assert_eq!(source.args(), vec!["--index-url", "https://pypi.org/simple"]);
    }

    #[test]
    fn the_isolated_pip_call_still_honours_pip_index_url() {
        let source = pip_source_with(env(&[("PIP_INDEX_URL", "https://mirrors.aliyun.com/pypi/simple/")]));
        assert_eq!(source.index_url, "https://mirrors.aliyun.com/pypi/simple/");
    }

    #[test]
    fn a_mirror_name_resolves_to_the_verified_index_url() {
        for name in ["aliyun", "ALIYUN", " tuna ", "huawei", "tencent", "ustc"] {
            let source = pip_source_with(env(&[("STRATA_PIP_MIRROR", name)]));
            assert!(source.index_url.starts_with("https://mirrors."), "{name}: {source:?}");
        }
        // An unknown name is not forwarded to pip; the official index is kept.
        let typo = pip_source_with(env(&[("STRATA_PIP_MIRROR", "aliyuny")]));
        assert_eq!(typo.index_url, PYPI_OFFICIAL);
    }

    #[test]
    fn an_explicit_url_beats_a_preset_and_pip_index_url() {
        let source = pip_source_with(env(&[
            ("PIP_INDEX_URL", "https://tuna.example/simple/"),
            ("STRATA_PIP_MIRROR", "tuna"),
            ("STRATA_PIP_INDEX_URL", "https://nexus.internal/pypi/simple"),
        ]));
        assert_eq!(source.index_url, "https://nexus.internal/pypi/simple");
    }

    #[test]
    fn a_bare_proxy_host_gets_a_scheme_and_reaches_every_download_flag() {
        let source = pip_source_with(env(&[("STRATA_PROXY", "127.0.0.1:7897"), ("STRATA_PIP_TIMEOUT", "60")]));
        assert_eq!(source.proxy.as_deref(), Some("http://127.0.0.1:7897"));
        assert_eq!(source.timeout, Some(60));
        assert_eq!(
            source.args(),
            vec![
                "--index-url",
                PYPI_OFFICIAL,
                "--proxy",
                "http://127.0.0.1:7897",
                "--timeout",
                "60"
            ]
        );
        // A scheme-qualified proxy is kept verbatim, and a nonsense timeout is dropped.
        let socks = pip_source_with(env(&[("ALL_PROXY", "socks5://127.0.0.1:1080"), ("STRATA_PIP_TIMEOUT", "0")]));
        assert_eq!(socks.proxy.as_deref(), Some("socks5://127.0.0.1:1080"));
        assert_eq!(socks.timeout, None);
    }

    #[test]
    fn strata_proxy_wins_over_the_inherited_one() {
        let source = pip_source_with(env(&[
            ("HTTPS_PROXY", "http://corp.example:3128"),
            ("STRATA_PROXY", "http://127.0.0.1:7897"),
        ]));
        assert_eq!(source.proxy.as_deref(), Some("http://127.0.0.1:7897"));
    }

    #[test]
    fn a_hugging_face_mirror_is_offered_before_the_official_endpoint() {
        assert_eq!(
            hf_endpoint_with(env(&[("STRATA_HF_MIRROR", "hf-mirror")])),
            Some("https://hf-mirror.com".to_owned())
        );
        assert_eq!(
            hf_endpoint_with(env(&[("HF_ENDPOINT", "https://hf-mirror.com/")])),
            Some("https://hf-mirror.com/".to_owned())
        );
        assert_eq!(hf_endpoint_with(env(&[])), None);
    }

    #[test]
    fn every_preset_is_https_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for (name, url) in PYPI_PRESETS.iter().chain(HF_PRESETS.iter()) {
            assert!(url.starts_with("https://"), "{name} is not https");
            assert!(!name.contains('.'), "{name} should be a bare preset name");
            assert!(seen.insert(*url), "{url} listed twice");
        }
    }
}
