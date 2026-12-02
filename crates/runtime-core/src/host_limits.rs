//! Capacity as the *container* sees it.
//!
//! A headless rental, a Docker/Kubernetes container and a VM with GPU passthrough all report the
//! host's `/proc/meminfo` and CPU list, while the quota the process may actually use is far
//! smaller. Measured on the CI-less test box used for #1 (Ubuntu 24.04 pod, Supermicro
//! SYS-4028GR-TR): `nproc` 64 but `cpu.max = 800000 100000` (8 cores); `MemTotal` 251 GiB but
//! `memory.max = 37580963840` (35 GiB); `/sys/class/drm` shows 8 cards while only `/dev/dri/card1`
//! was allocated, and `/proc/driver/nvidia/gpus` lists all 7 host GPUs while only `/dev/nvidia0`
//! exists. RAM, CPU and the GPU list all feed scheduling (`resource_assessment`,
//! `tuning_restart::check_restart_ram`, `disk` sizing) and the diagnostics text, so an
//! unclamped figure makes the manager plan work the kernel will not honour, and the service is
//! OOM-killed or throttled.
//!
//! Every probe here is read-only. A missing or unreadable file leaves the field `None` and the
//! caller keeps the OS figure; nothing in this module can fail.
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

pub const CGROUP_ROOT: &str = "/sys/fs/cgroup";
pub const DEV_ROOT: &str = "/dev";
pub const DEV_DRI: &str = "/dev/dri";
const UNLIMITED_V1: u64 = 9_223_372_036_854_771_712;

/// Effective host memory plus the raw OS figures, so a UI can show both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Memory {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub os_total_bytes: u64,
    pub os_available_bytes: u64,
    /// The smallest finite cgroup memory limit above the current usage, when the quota is what
    /// binds. `None` means "the OS figure already is the capacity".
    pub quota_bytes: Option<u64>,
    pub source: &'static str,
}

impl Memory {
    /// The quota is below what the OS advertises: a container or a cgroup slice.
    pub fn capped(&self) -> bool {
        self.quota_bytes.is_some()
    }
}

/// Effective CPU allowance in cores, plus what the kernel lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cpu {
    pub effective_cores: usize,
    pub visible_cores: usize,
    /// `cpu.max` / CFS quota converted to whole cores, when capped by bandwidth.
    pub quota_cores: Option<usize>,
    pub source: &'static str,
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// A byte limit file: `max` (cgroup v2), `-1`/`0` and the v1 `PAGE_COUNTER_MAX` sentinel all mean
/// "unlimited" and become `None`.
pub fn parse_byte_limit(text: &str) -> Option<u64> {
    let text = text.trim();
    if text == "max" || text == "-1" || text == "0" {
        return None;
    }
    let value = text.parse::<u64>().ok()?;
    (value > 0 && value < UNLIMITED_V1).then_some(value)
}

/// cgroup v2 `cpu.max`: `quota period`, or `max period` when unlimited.
pub fn parse_cpu_max(text: &str) -> Option<f64> {
    let (quota, period) = text.trim().split_once(' ')?;
    if quota == "max" {
        return None;
    }
    let quota = quota.parse::<f64>().ok()?;
    let period = period.trim().parse::<f64>().ok()?;
    (quota > 0.0 && period > 0.0).then_some(quota / period)
}

/// cgroup v1 `cpu.cfs_quota_us` / `cpu.cfs_period_us`; a negative quota means unlimited.
pub fn parse_cfs_quota(quota: &str, period: &str) -> Option<f64> {
    let quota = quota.trim().parse::<f64>().ok()?;
    let period = period.trim().parse::<f64>().ok()?;
    (quota > 0.0 && period > 0.0).then_some(quota / period)
}

/// A CPU list such as `0-3,8,10-11` (`cpuset.cpus.effective`, `Cpus_allowed_list`) as a count.
pub fn parse_cpu_list(text: &str) -> Option<usize> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut count = 0_usize;
    for part in text.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.split_once('-') {
            Some((first, last)) => {
                let first = first.trim().parse::<usize>().ok()?;
                let last = last.trim().parse::<usize>().ok()?;
                if last < first {
                    return None;
                }
                count += last - first + 1;
            }
            None => {
                part.parse::<usize>().ok()?;
                count += 1;
            }
        }
    }
    (count > 0).then_some(count)
}

/// Clamp the OS figures to a cgroup quota. `current` is the cgroup's own usage, which is what a
/// container actually has left; the OS `available` counts the whole host.
pub fn clamp_memory(
    os_total: u64,
    os_available: u64,
    limit: Option<u64>,
    current: Option<u64>,
) -> (u64, u64, Option<u64>) {
    let Some(limit) = limit.filter(|limit| *limit < os_total) else {
        return (os_total, os_available, None);
    };
    let used = current.unwrap_or(0).min(limit);
    (
        limit,
        limit.saturating_sub(used).min(os_available),
        Some(limit),
    )
}

/// The cores a cgroup may actually run on: the smaller of the CPU list and the bandwidth quota.
/// A fractional quota rounds down (7.5 cores becomes 7) so scheduling stays inside the slice.
pub fn effective_cores(visible: usize, quota: Option<f64>, cpuset: Option<usize>) -> usize {
    let mut cores = visible.max(1);
    if let Some(cpuset) = cpuset {
        cores = cores.min(cpuset);
    }
    if let Some(quota) = quota {
        cores = cores.min(quota.floor() as usize).max(1);
    }
    cores
}

/// One line of `/proc/self/cgroup` as `(controller list, path)`. The unified hierarchy writes an
/// empty controller list (`0::/kubepods/...`); v1 writes one line per controller
/// (`11:memory:/kubepods/...`), and its files live under `/sys/fs/cgroup/<controller>/`.
fn cgroup_lines(proc_file: &Path) -> Vec<(String, String)> {
    let Some(text) = read_trimmed(proc_file) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, ':');
            let (_hierarchy, controllers, path) = (parts.next()?, parts.next()?, parts.next()?);
            Some((
                controllers.trim().to_owned(),
                path.trim_start_matches('/').to_owned(),
            ))
        })
        .collect()
}

/// Append `base/<path>` and every directory above it down to `base`: an inner slice can be
/// unlimited while the parent slice carries the quota.
fn push_chain(base: &Path, path: &str, dirs: &mut Vec<PathBuf>) {
    if path.is_empty() {
        dirs.push(base.to_path_buf());
        return;
    }
    let mut dir = base.join(path);
    while dir.starts_with(base) {
        dirs.push(dir.clone());
        match dir.parent() {
            Some(parent) if parent != base => dir = parent.to_path_buf(),
            _ => {
                dirs.push(base.to_path_buf());
                break;
            }
        }
    }
}

/// The cgroup v2 (unified) directories of this process, most specific first. In a Kubernetes pod
/// the path is `/` and the limits sit at the root of the cgroup namespace.
fn unified_dirs(root: &Path, proc_file: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for (controllers, path) in cgroup_lines(proc_file) {
        if controllers.is_empty() {
            push_chain(root, &path, &mut dirs);
        }
    }
    dirs.push(root.to_path_buf());
    dirs.dedup();
    dirs
}

/// The cgroup v1 mount directories for one controller, most specific first. The controller
/// directory itself is always probed too: that is the layout of a hybrid host, and of a fixture.
fn v1_dirs(root: &Path, controller: &str, proc_file: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for (controllers, path) in cgroup_lines(proc_file) {
        if controllers.split(',').any(|name| name == controller) {
            push_chain(&root.join(controller), &path, &mut dirs);
        }
    }
    dirs.push(root.join(controller));
    dirs.dedup();
    dirs
}

/// The strictest finite memory limit over the process's cgroup chain: v2 `memory.max`, then the
/// v1 `memory.limit_in_bytes`. Returns `(limit, current usage, source)`.
pub fn memory_quota(root: &Path) -> Option<(u64, Option<u64>, &'static str)> {
    memory_quota_in(root, Path::new("/proc/self/cgroup"))
}

fn memory_quota_in(root: &Path, proc_file: &Path) -> Option<(u64, Option<u64>, &'static str)> {
    let mut best: Option<(u64, Option<u64>, &'static str)> = None;
    for dir in unified_dirs(root, proc_file) {
        let current = read_trimmed(&dir.join("memory.current")).and_then(|text| text.parse().ok());
        if let Some(limit) =
            read_trimmed(&dir.join("memory.max")).and_then(|text| parse_byte_limit(&text))
        {
            if best.as_ref().is_none_or(|(best, _, _)| limit < *best) {
                best = Some((limit, current, "cgroup-v2"));
            }
        }
    }
    for dir in v1_dirs(root, "memory", proc_file) {
        let current =
            read_trimmed(&dir.join("memory.usage_in_bytes")).and_then(|text| text.parse().ok());
        if let Some(limit) = read_trimmed(&dir.join("memory.limit_in_bytes"))
            .and_then(|text| parse_byte_limit(&text))
        {
            if best.as_ref().is_none_or(|(best, _, _)| limit < *best) {
                best = Some((limit, current, "cgroup-v1"));
            }
        }
    }
    best
}

fn cpu_quota_cores(root: &Path) -> Option<(f64, &'static str)> {
    cpu_quota_cores_in(root, Path::new("/proc/self/cgroup"))
}

fn cpu_quota_cores_in(root: &Path, proc_file: &Path) -> Option<(f64, &'static str)> {
    let mut best: Option<(f64, &'static str)> = None;
    for dir in unified_dirs(root, proc_file) {
        if let Some(cores) =
            read_trimmed(&dir.join("cpu.max")).and_then(|text| parse_cpu_max(&text))
        {
            if best.as_ref().is_none_or(|(best, _)| cores < *best) {
                best = Some((cores, "cgroup-v2"));
            }
        }
    }
    for dir in v1_dirs(root, "cpu", proc_file) {
        if let (Some(quota), Some(period)) = (
            read_trimmed(&dir.join("cpu.cfs_quota_us")),
            read_trimmed(&dir.join("cpu.cfs_period_us")),
        ) {
            if let Some(cores) = parse_cfs_quota(&quota, &period) {
                if best.as_ref().is_none_or(|(best, _)| cores < *best) {
                    best = Some((cores, "cgroup-v1"));
                }
            }
        }
    }
    best
}

fn cpuset_cores(root: &Path) -> Option<usize> {
    cpuset_cores_in(root, Path::new("/proc/self/cgroup"))
}

fn cpuset_cores_in(root: &Path, proc_file: &Path) -> Option<usize> {
    unified_dirs(root, proc_file)
        .into_iter()
        .find_map(|dir| {
            read_trimmed(&dir.join("cpuset.cpus.effective")).and_then(|text| parse_cpu_list(&text))
        })
        .or_else(|| {
            v1_dirs(root, "cpuset", proc_file)
                .into_iter()
                .find_map(|dir| {
                    read_trimmed(&dir.join("cpuset.cpus")).and_then(|text| parse_cpu_list(&text))
                })
        })
}

/// OS memory (`/proc/meminfo`) clamped to the cgroup quota.
pub fn memory(os_total: u64, os_available: u64) -> Memory {
    let quota = memory_quota(Path::new(CGROUP_ROOT));
    let (limit, current, source) = match quota {
        Some((limit, current, source)) => (Some(limit), current, source),
        None => (None, None, "os"),
    };
    let (total, available, quota) = clamp_memory(os_total, os_available, limit, current);
    Memory {
        total_bytes: total,
        available_bytes: available,
        os_total_bytes: os_total,
        os_available_bytes: os_available,
        quota_bytes: quota,
        source,
    }
}

/// Visible cores clamped to the cgroup CPU quota and cpuset.
pub fn cpu(visible_cores: usize) -> Cpu {
    let root = Path::new(CGROUP_ROOT);
    let quota = cpu_quota_cores(root);
    let (cores, source) = match quota {
        Some((cores, source)) => (Some(cores), source),
        None => (None, "os"),
    };
    let cpuset = cpuset_cores(root);
    let effective = effective_cores(visible_cores, cores, cpuset);
    let capped = effective != visible_cores;
    let quota_cores = cores.map(|cores| cores.floor() as usize);
    Cpu {
        effective_cores: effective,
        visible_cores: visible_cores.max(effective),
        quota_cores: if capped { quota_cores } else { None },
        source: binding_source(effective, visible_cores, quota_cores, cpuset, source),
    }
}

/// Which limit actually bound the core count. `effective` is the minimum of the visible count,
/// the floored bandwidth quota and the cpuset size, so the cpuset is only named when it is the
/// tighter of the two — naming the quota otherwise is what a scheduler needs to know.
fn binding_source(
    effective: usize,
    visible_cores: usize,
    quota_cores: Option<usize>,
    cpuset: Option<usize>,
    quota_source: &'static str,
) -> &'static str {
    if effective == visible_cores {
        return "os";
    }
    if cpuset.is_some() && quota_cores.is_none_or(|quota| effective < quota) {
        "cpuset"
    } else {
        quota_source
    }
}

/// `true` when this process runs in a container: a dockerenv marker, a container-manager cgroup
/// path, or a cgroup quota tighter than the OS figures.
pub fn container_detected() -> bool {
    if Path::new("/.dockerenv").exists() {
        return true;
    }
    if let Ok(text) = fs::read_to_string("/proc/1/cgroup") {
        if text.contains("kubepods") || text.contains("docker") || text.contains("containerd") {
            return true;
        }
    }
    memory_quota(Path::new(CGROUP_ROOT)).is_some()
        || cpu_quota_cores(Path::new(CGROUP_ROOT)).is_some()
}

/// The DRM card numbers the runtime actually handed this container. `dri_root` is `/dev/dri` and
/// `drm_root` is `/sys/class/drm`: a container given only the render node (`renderD128`, the usual
/// compute/ROCm layout) is credited with the card that node belongs to. `None` when `/dev/dri` is
/// absent, which means "no filtering possible" (bare metal without DRM, or a non-Linux platform)
/// rather than "no cards".
pub fn dri_card_indices(dri_root: &Path, drm_root: &Path) -> Option<HashSet<u32>> {
    let entries = fs::read_dir(dri_root).ok()?;
    let mut cards = HashSet::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(index) = name
            .strip_prefix("card")
            .and_then(|rest| rest.parse::<u32>().ok())
        {
            cards.insert(index);
        } else if let Some(minor) = name
            .strip_prefix("renderD")
            .and_then(|rest| rest.parse::<u32>().ok())
        {
            if let Some(card) = card_of_render_node(drm_root, minor) {
                cards.insert(card);
            }
        }
    }
    (!cards.is_empty()).then_some(cards)
}

/// `/sys/class/drm/renderD128` is a link to `../card1/renderD128`; that is the only place the
/// render node's card number is recorded.
fn card_of_render_node(drm_root: &Path, minor: u32) -> Option<u32> {
    let target = fs::read_link(drm_root.join(format!("renderD{minor}"))).ok()?;
    target.components().find_map(|part| match part {
        std::path::Component::Normal(name) => name
            .to_string_lossy()
            .strip_prefix("card")
            .and_then(|rest| rest.parse::<u32>().ok()),
        _ => None,
    })
}

/// `/dev/nvidia<N>` minors the container owns.
pub fn nvidia_device_minors(dev_root: &Path) -> Option<HashSet<u32>> {
    let entries = fs::read_dir(dev_root).ok()?;
    let mut minors = HashSet::new();
    for entry in entries.flatten() {
        if let Some(minor) = entry
            .file_name()
            .to_string_lossy()
            .strip_prefix("nvidia")
            .and_then(|rest| rest.parse::<u32>().ok())
        {
            minors.insert(minor);
        }
    }
    (!minors.is_empty()).then_some(minors)
}

/// One `/proc/driver/nvidia/gpus/<pci>/information` file: the model and its device minor.
pub fn parse_nvidia_information(text: &str) -> Option<(u32, String)> {
    let mut minor = None;
    let mut model = None;
    for line in text.lines() {
        if let Some(value) = line.split_once("Device Minor:") {
            minor = value.1.trim().parse::<u32>().ok();
        } else if let Some(value) = line.split_once("Model:") {
            model = Some(value.1.trim().to_owned());
        }
    }
    Some((minor?, model?.trim().to_owned()))
}

/// NVIDIA cards this process can open, from the driver's own proc entries.
///
/// `/proc/driver/nvidia` is a host-wide file: on the test box it lists all 7 GPUs of the machine
/// while the container owns one, so a card only counts when its `/dev/nvidia<minor>` node exists.
/// Used when `nvidia-smi` is missing (a container with the driver libraries but no CLI).
pub fn nvidia_proc_gpus(proc_root: &Path, dev_root: &Path) -> Vec<(u32, String)> {
    let minors = nvidia_device_minors(dev_root);
    let Ok(entries) = fs::read_dir(proc_root) else {
        return Vec::new();
    };
    let mut gpus = Vec::new();
    for entry in entries.flatten().take(64) {
        let Some((minor, model)) = parse_nvidia_information(
            &fs::read_to_string(entry.path().join("information")).unwrap_or_default(),
        ) else {
            continue;
        };
        if minors
            .as_ref()
            .is_some_and(|minors| !minors.contains(&minor))
        {
            continue;
        }
        gpus.push((minor, model));
    }
    gpus.sort();
    gpus.dedup();
    gpus
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn unlimited_markers_are_not_a_quota() {
        assert_eq!(parse_byte_limit("max"), None);
        assert_eq!(parse_byte_limit("-1"), None);
        assert_eq!(parse_byte_limit("9223372036854771712"), None);
        assert_eq!(parse_byte_limit("37580963840\n"), Some(37580963840));
        assert_eq!(parse_byte_limit("nonsense"), None);
    }

    #[test]
    fn cpu_bandwidth_and_cpuset_parsing() {
        // The test box: 8 cores of a 64-core host, every core allowed.
        assert_eq!(parse_cpu_max("800000 100000"), Some(8.0));
        assert_eq!(parse_cpu_max("max 100000"), None);
        assert_eq!(parse_cpu_max("750000 100000"), Some(7.5));
        assert_eq!(parse_cfs_quota("-1", "100000"), None);
        assert_eq!(parse_cfs_quota("800000", "100000"), Some(8.0));
        assert_eq!(parse_cpu_list("0-63"), Some(64));
        assert_eq!(parse_cpu_list("0-3,8,10-11"), Some(7));
        assert_eq!(parse_cpu_list(""), None);
        assert_eq!(effective_cores(64, Some(8.0), Some(64)), 8);
        assert_eq!(effective_cores(64, Some(7.5), None), 7);
        assert_eq!(effective_cores(64, None, Some(4)), 4);
        assert_eq!(effective_cores(8, None, None), 8);
    }

    /// The label names the limit that bound the count, not merely a limit that exists.
    #[test]
    fn the_binding_limit_is_the_one_named_as_source() {
        // The test box: 8 cores of a 64-core host through `cpu.max`, every core allowed.
        assert_eq!(
            binding_source(8, 64, Some(8), Some(64), "cgroup-v2"),
            "cgroup-v2"
        );
        // A cpuset of four under a looser bandwidth quota: the cpuset binds.
        assert_eq!(
            binding_source(4, 64, Some(8), Some(4), "cgroup-v2"),
            "cpuset"
        );
        // A fractional 7.5-core quota (floored to 7) tighter than the cpuset: the quota binds.
        assert_eq!(
            binding_source(7, 64, Some(7), Some(64), "cgroup-v1"),
            "cgroup-v1"
        );
        // A cpuset with no bandwidth quota at all.
        assert_eq!(binding_source(4, 64, None, Some(4), "os"), "cpuset");
        // Nothing clamped the visible count.
        assert_eq!(binding_source(64, 64, None, Some(64), "os"), "os");
    }

    #[test]
    fn the_quota_bounds_total_and_available_ram() {
        let host = 263_989_852 * 1024;
        let available = 245_978_332 * 1024;
        let quota = 37_580_963_840;
        let (total, free, capped) = clamp_memory(host, available, Some(quota), Some(9_761_116_160));
        assert_eq!(total, quota);
        assert_eq!(free, quota - 9_761_116_160);
        assert_eq!(capped, Some(quota));
        // No quota, or a quota above the machine, keeps the OS figures.
        assert_eq!(
            clamp_memory(host, available, None, None),
            (host, available, None)
        );
        assert_eq!(
            clamp_memory(host, available, Some(host + 1), None),
            (host, available, None)
        );
    }

    /// A fixture shaped like the rental box: a v2 slice with 35 GiB and 8 cores.
    fn v2_box(root: &Path, memory_max: &str, cpu_max: &str) {
        fs::create_dir_all(root).unwrap();
        fs::write(root.join("memory.max"), format!("{memory_max}\n")).unwrap();
        fs::write(root.join("memory.current"), "9761116160\n").unwrap();
        fs::write(root.join("cpu.max"), format!("{cpu_max}\n")).unwrap();
        fs::write(root.join("cpuset.cpus.effective"), "0-63\n").unwrap();
    }

    #[test]
    fn reads_a_v2_quota_from_the_cgroup_root() {
        let temp = tempfile::tempdir().unwrap();
        v2_box(temp.path(), "37580963840", "800000 100000");
        let (limit, current, source) = memory_quota(temp.path()).unwrap();
        assert_eq!(limit, 37_580_963_840);
        assert_eq!(current, Some(9_761_116_160));
        assert_eq!(source, "cgroup-v2");
        assert_eq!(
            cpu_quota_cores(temp.path()).map(|(cores, _)| cores),
            Some(8.0)
        );
        assert_eq!(cpuset_cores(temp.path()), Some(64));
    }

    #[test]
    fn v1_layout_is_recognised() {
        let temp = tempfile::tempdir().unwrap();
        let memory_dir = temp.path().join("memory");
        fs::create_dir_all(&memory_dir).unwrap();
        fs::create_dir_all(temp.path().join("cpu")).unwrap();
        fs::write(memory_dir.join("memory.limit_in_bytes"), "37580963840\n").unwrap();
        fs::write(memory_dir.join("memory.usage_in_bytes"), "1048576\n").unwrap();
        fs::write(temp.path().join("cpu/cpu.cfs_quota_us"), "800000\n").unwrap();
        fs::write(temp.path().join("cpu/cpu.cfs_period_us"), "100000\n").unwrap();
        let (limit, current, source) = memory_quota(temp.path()).unwrap();
        assert_eq!(
            (limit, current, source),
            (37_580_963_840, Some(1_048_576), "cgroup-v1")
        );
        assert_eq!(
            cpu_quota_cores(temp.path()).map(|(cores, _)| cores),
            Some(8.0)
        );
    }

    /// The v1 files of a container live under the path recorded in its cgroup file, and in a
    /// Kubernetes pod the limit sits on the pod slice rather than on the container leaf.
    #[test]
    fn a_v1_container_quota_is_read_at_its_own_path() {
        let temp = tempfile::tempdir().unwrap();
        let leaf = "kubepods/burstable/pod0e3d/docker/deadbeef";
        fs::create_dir_all(temp.path().join("proc/self")).unwrap();
        let proc_file = temp.path().join("proc/self/cgroup");
        fs::write(
            &proc_file,
            format!(
                "11:memory:/{leaf}\n10:cpuset:/{leaf}\n3:cpu,cpuacct:/{leaf}\n\
                 2:devices:/\n1:name=systemd:/{leaf}\n0::/\n"
            ),
        )
        .unwrap();
        fs::create_dir_all(temp.path().join("memory").join(leaf)).unwrap();
        fs::create_dir_all(temp.path().join("cpu").join(leaf)).unwrap();
        fs::create_dir_all(temp.path().join("cpuset/kubepods/burstable/pod0e3d")).unwrap();
        // The pod slice holds the quota; the container leaf itself is unlimited.
        let pod = temp.path().join("memory/kubepods/burstable/pod0e3d");
        fs::write(pod.join("memory.limit_in_bytes"), "37580963840\n").unwrap();
        fs::write(pod.join("memory.usage_in_bytes"), "1048576\n").unwrap();
        fs::write(
            temp.path()
                .join("memory")
                .join(leaf)
                .join("memory.limit_in_bytes"),
            "-1\n",
        )
        .unwrap();
        let cpu_pod = temp.path().join("cpu/kubepods/burstable/pod0e3d");
        fs::write(cpu_pod.join("cpu.cfs_quota_us"), "800000\n").unwrap();
        fs::write(cpu_pod.join("cpu.cfs_period_us"), "100000\n").unwrap();
        fs::write(
            temp.path().join("cpu").join(leaf).join("cpu.cfs_quota_us"),
            "-1\n",
        )
        .unwrap();
        fs::write(
            temp.path().join("cpu").join(leaf).join("cpu.cfs_period_us"),
            "100000\n",
        )
        .unwrap();
        fs::write(
            temp.path()
                .join("cpuset/kubepods/burstable/pod0e3d/cpuset.cpus"),
            "0-7\n",
        )
        .unwrap();

        let (limit, current, source) = memory_quota_in(temp.path(), &proc_file).unwrap();
        assert_eq!(
            (limit, current, source),
            (37_580_963_840, Some(1_048_576), "cgroup-v1")
        );
        assert_eq!(
            cpu_quota_cores_in(temp.path(), &proc_file),
            Some((8.0, "cgroup-v1"))
        );
        assert_eq!(cpuset_cores_in(temp.path(), &proc_file), Some(8));
    }

    #[test]
    fn a_machine_without_cgroups_keeps_the_os_figures() {
        let temp = tempfile::tempdir().unwrap();
        assert!(memory_quota(temp.path()).is_none());
        assert!(cpu_quota_cores(temp.path()).is_none());
        assert_eq!(cpuset_cores(temp.path()), None);
    }

    #[test]
    fn phantom_gpus_are_filtered_by_the_device_nodes_they_lack() {
        let temp = tempfile::tempdir().unwrap();
        let proc_root = temp.path().join("proc/driver/nvidia/gpus");
        let dev_root = temp.path().join("dev");
        // The test box: 7 host GPUs in procfs, only /dev/nvidia0 was allocated.
        for (pci, minor) in [
            ("0000:04:00.0", 0),
            ("0000:05:00.0", 1),
            ("0000:09:00.0", 2),
            ("0000:85:00.0", 4),
        ] {
            let dir = proc_root.join(pci);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("information"),
                format!(
                    "Model:\t\t NVIDIA GeForce RTX 3070\nIRQ:   \t\t 297\nBus Location: \t {pci}\nDevice Minor: \t {minor}\n"
                ),
            )
            .unwrap();
        }
        fs::create_dir_all(&dev_root).unwrap();
        fs::write(dev_root.join("nvidiactl"), "").unwrap();
        fs::write(dev_root.join("nvidia0"), "").unwrap();
        let gpus = nvidia_proc_gpus(&proc_root, &dev_root);
        assert_eq!(gpus, vec![(0, "NVIDIA GeForce RTX 3070".to_owned())]);
        // No /dev at all (bare metal without a device cgroup): keep every card.
        let unfiltered = nvidia_proc_gpus(&proc_root, &temp.path().join("missing"));
        assert_eq!(unfiltered.len(), 4);
        // DRM nodes follow the same rule.
        let drm_root = temp.path().join("sys/class/drm");
        fs::write(dev_root.join("card1"), "").unwrap();
        assert_eq!(
            dri_card_indices(&dev_root, &drm_root),
            Some([1].into_iter().collect())
        );
        assert_eq!(
            dri_card_indices(&temp.path().join("missing"), &drm_root),
            None
        );
    }

    /// A compute container is often handed only the render node. `/sys/class/drm/renderD128` is a
    /// link to `../card1/renderD128`, and that link is the only place the card number is recorded.
    #[test]
    #[cfg(unix)]
    fn a_render_node_is_credited_to_its_own_card() {
        let temp = tempfile::tempdir().unwrap();
        let dev_root = temp.path().join("dev/dri");
        let drm_root = temp.path().join("sys/class/drm");
        fs::create_dir_all(&dev_root).unwrap();
        fs::create_dir_all(drm_root.join("card1")).unwrap();
        std::os::unix::fs::symlink("../card1/renderD128", drm_root.join("renderD128")).unwrap();
        fs::write(dev_root.join("renderD128"), "").unwrap();
        assert_eq!(
            dri_card_indices(&dev_root, &drm_root),
            Some([1].into_iter().collect())
        );
        // A /dev with no drm sysfs to map against: no card can be named, so nothing is claimed.
        assert_eq!(
            dri_card_indices(&dev_root, &temp.path().join("missing")),
            None
        );
    }

    #[test]
    fn information_parsing_tolerates_the_real_layout() {
        let (minor, model) = parse_nvidia_information(
            "Model: \t\t NVIDIA GeForce RTX 3070\nIRQ:   \t\t 297\nGPU UUID: \t GPU-23c320a9\nDevice Minor: \t 0\n",
        )
        .unwrap();
        assert_eq!((minor, model.as_str()), (0, "NVIDIA GeForce RTX 3070"));
        assert!(parse_nvidia_information("Model: \t\t broken").is_none());
    }
}
