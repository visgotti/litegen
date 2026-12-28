//! How much memory this process may use: what the machine has, or less when
//! the process runs in a control group with a limit, as a container or a
//! systemd service does. Linux says both, in files. Elsewhere litegen can't
//! tell, and says so rather than guess.

use std::path::{Component, Path, PathBuf};

/// The most memory this process may use, and what holds it to that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    pub bytes: u64,
    pub held_by: HeldBy,
}

/// What bounds a process's memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldBy {
    /// What the machine has.
    Machine,
    /// The limit of the process's control group, or of one above it.
    ControlGroup,
}

impl std::fmt::Display for HeldBy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            HeldBy::Machine => "what the machine has",
            HeldBy::ControlGroup => "the limit of its container or control group",
        })
    }
}

/// The most memory this process may use; `None` where litegen can't tell.
pub fn memory() -> Option<Memory> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    memory_by(&|file| std::fs::read_to_string(file).ok())
}

/// The text of a file, or `None` for one that can't be read.
type Read<'a> = &'a dyn Fn(&Path) -> Option<String>;

/// [`memory`], by the files as `read` gives them.
fn memory_by(read: Read<'_>) -> Option<Memory> {
    let file = |path: &str| read(Path::new(path)).unwrap_or_default();
    let group = group_limit(&file("/proc/self/cgroup"), &file("/proc/self/mountinfo"), read);
    let machine = mem_total(&file("/proc/meminfo"));
    let held_by = |held_by| move |bytes| Memory { bytes, held_by };
    // A limit above what the machine has is none.
    let both = [group.map(held_by(HeldBy::ControlGroup)), machine.map(held_by(HeldBy::Machine))];
    both.into_iter().flatten().min_by_key(|memory| memory.bytes)
}

/// `MemTotal:        2014156 kB`, of `/proc/meminfo`.
fn mem_total(meminfo: &str) -> Option<u64> {
    let total = meminfo.lines().find_map(|line| line.strip_prefix("MemTotal:"))?;
    let kib: u64 = total.trim().strip_suffix("kB")?.trim().parse().ok()?;
    kib.checked_mul(1024).filter(|bytes| *bytes > 0)
}

/// The least limit of the process's control group and of those above it, as
/// far up as it can see: a container is shown its own as the topmost.
fn group_limit(groups: &str, mounts: &str, read: Read<'_>) -> Option<u64> {
    mounts.lines().filter_map(Groups::mounted_by).filter_map(|tree| tree.least_limit(groups, read)).min()
}

/// A tree of control groups that is mounted and can limit memory: the one of
/// version 2, or version 1's for memory.
struct Groups {
    /// The group that is mounted.
    top: PathBuf,
    /// Where.
    at: PathBuf,
    version_2: bool,
}

impl Groups {
    /// By a line of `/proc/self/mountinfo`: id, parent, device, the group,
    /// where it is mounted, options and tags, then a lone hyphen, the kind of
    /// file system, its source and its own options.
    fn mounted_by(line: &str) -> Option<Self> {
        let (mount, kind) = line.split_once(" - ")?;
        let mut kind = kind.split(' ');
        let version_2 = match kind.next()? {
            "cgroup2" => true,
            "cgroup" if kind.nth(1)?.split(',').any(|option| option == "memory") => false,
            _ => return None,
        };
        let mut mount = mount.split(' ').skip(3).map(path_in_mountinfo);
        Some(Self { top: mount.next()?, at: mount.next()?, version_2 })
    }

    /// The process's group in this tree, by `/proc/self/cgroup`: `0::/a/b` in
    /// version 2, and `4:memory:/a/b` in version 1.
    fn of_this_process<'a>(&self, groups: &'a str) -> Option<&'a Path> {
        groups.lines().find_map(|line| {
            let mut fields = line.splitn(3, ':');
            let (tree, controllers, path) = (fields.next()?, fields.next()?, fields.next()?);
            let ours = if self.version_2 { (tree, controllers) == ("0", "") } else { controllers.split(',').any(|c| c == "memory") };
            ours.then(|| Path::new(path))
        })
    }

    fn least_limit(&self, groups: &str, read: Read<'_>) -> Option<u64> {
        // What is mounted may be the process's own group and not say so: a
        // path that isn't below it is given up for it.
        let below = self
            .of_this_process(groups)
            .and_then(|group| group.strip_prefix(&self.top).ok())
            .filter(|below| below.components().all(|part| matches!(part, Component::Normal(_))))
            .unwrap_or(Path::new(""));
        let file = if self.version_2 { "memory.max" } else { "memory.limit_in_bytes" };
        let own = self.at.join(below);
        own.ancestors().take_while(|group| group.starts_with(&self.at)).filter_map(|group| limit_in(&read(&group.join(file))?)).min()
    }
}

/// A limit in bytes. Version 2 writes `max` for none, and version 1 the
/// largest number of whole pages below 2^63.
fn limit_in(text: &str) -> Option<u64> {
    text.trim().parse().ok().filter(|bytes| (1..1 << 60).contains(bytes))
}

/// A path as mountinfo writes it, where a space is `\040`.
fn path_in_mountinfo(field: &str) -> PathBuf {
    let mut parts = field.split('\\');
    let mut path = parts.next().unwrap_or_default().to_string();
    for part in parts {
        match part.get(..3).and_then(|octal| u8::from_str_radix(octal, 8).ok()) {
            Some(byte) => {
                path.push(char::from(byte));
                path.push_str(&part[3..]);
            }
            None => {
                path.push('\\');
                path.push_str(part);
            }
        }
    }
    path.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use HeldBy::{ControlGroup, Machine};

    /// A machine of 2 GB, as a cloud's smallest are: a little less is there
    /// for processes.
    const MEMINFO: &str = "MemTotal:        2014156 kB\nMemFree:          118432 kB\nMemAvailable:    1202304 kB\nSwapTotal:       2097148 kB\n";
    const MACHINE: u64 = 2_014_156 * 1024;

    /// Version 2's tree as a systemd machine mounts it, among other mounts.
    const V2_MOUNTS: &str = "22 1 252:1 / / rw,relatime shared:1 - ext4 /dev/vda1 rw,discard\n\
        24 22 0:22 / /sys rw,nosuid,nodev,noexec,relatime shared:7 - sysfs sysfs rw\n\
        28 24 0:26 / /sys/fs/cgroup rw,nosuid,nodev,noexec,relatime shared:9 - cgroup2 cgroup2 rw,nsdelegate,memory_recursiveprot\n";

    /// What [`memory`] says where these files, and no others, can be read.
    fn memory_with(files: &[(&str, &str)]) -> Option<Memory> {
        memory_by(&|path| files.iter().find(|(name, _)| Path::new(name) == path).map(|(_, text)| text.to_string()))
    }

    /// [`memory_with`] these files on the machine of [`MEMINFO`].
    fn bytes_and_by(files: &[(&str, &str)]) -> (u64, HeldBy) {
        let files: Vec<_> = files.iter().copied().chain([("/proc/meminfo", MEMINFO)]).collect();
        let memory = memory_with(&files).expect("the machine's memory is known at least");
        (memory.bytes, memory.held_by)
    }

    #[test]
    fn without_a_control_group_it_is_what_the_machine_has() {
        assert_eq!(bytes_and_by(&[]), (MACHINE, Machine));
        assert_eq!(bytes_and_by(&[("/proc/self/cgroup", ""), ("/proc/self/mountinfo", "nonsense\n1 2 3 - \n")]), (MACHINE, Machine));
        assert_eq!(memory_with(&[]), None, "nothing to go by, nothing said");
        for broken in ["", "MemFree: 1 kB\n", "MemTotal: lots kB\n", "MemTotal: 12\n", "MemTotal: 0 kB\n"] {
            assert_eq!(memory_with(&[("/proc/meminfo", broken)]), None, "{broken:?}");
        }
    }

    /// Docker and Kubernetes on version 2: the container sees its own group
    /// as the topmost.
    #[test]
    fn a_containers_limit_holds_in_version_2() {
        let mounts = "1203 1187 0:22 / /sys ro,nosuid,nodev,noexec,relatime - sysfs sysfs ro\n\
            1204 1203 0:26 / /sys/fs/cgroup ro,nosuid,nodev,noexec,relatime - cgroup2 cgroup rw,nsdelegate,memory_recursiveprot\n";
        let with = |max: &str| bytes_and_by(&[("/proc/self/cgroup", "0::/\n"), ("/proc/self/mountinfo", mounts), ("/sys/fs/cgroup/memory.max", max)]);
        assert_eq!(with("536870912\n"), (512 << 20, ControlGroup));
        assert_eq!(with("max\n"), (MACHINE, Machine), "no limit");
        assert_eq!(with("8589934592\n"), (MACHINE, Machine), "a limit of more than the machine has is none");
        for broken in ["", "0\n", "-1\n", "much\n"] {
            assert_eq!(with(broken), (MACHINE, Machine), "{broken:?}");
        }
    }

    /// A systemd service: its own group is far down the tree, and any one of
    /// those above it may be the tightest.
    #[test]
    fn the_tightest_of_its_group_and_those_above_holds() {
        let with = |service: &str, slice: &str| {
            bytes_and_by(&[
                ("/proc/self/cgroup", "0::/system.slice/web.slice/litegen.service\n"),
                ("/proc/self/mountinfo", V2_MOUNTS),
                // The machine's own group has no such file.
                ("/sys/fs/cgroup/system.slice/memory.max", "max\n"),
                ("/sys/fs/cgroup/system.slice/web.slice/memory.max", slice),
                ("/sys/fs/cgroup/system.slice/web.slice/litegen.service/memory.max", service),
                ("/sys/fs/cgroup/another.slice/memory.max", "1048576\n"),
                ("/sys/fs/memory.max", "1048576\n"),
            ])
        };
        assert_eq!(with("1073741824\n", "max\n"), (1 << 30, ControlGroup), "the service's own");
        assert_eq!(with("1073741824\n", "536870912\n"), (512 << 20, ControlGroup), "the slice's is tighter");
        assert_eq!(with("max\n", "536870912\n"), (512 << 20, ControlGroup), "only the slice has one");
        assert_eq!(with("max\n", "max\n"), (MACHINE, Machine));
    }

    /// Docker on version 1: each controller has a tree of its own, and what is
    /// mounted in the container is the container's group, under its full name.
    /// No limit is a number no machine has.
    #[test]
    fn a_containers_limit_holds_in_version_1() {
        let groups = "12:cpu,cpuacct:/docker/4f1c\n5:memory:/docker/4f1c\n1:name=systemd:/docker/4f1c\n0::/system.slice/containerd.service\n";
        let mounts = "734 733 0:30 /docker/4f1c /sys/fs/cgroup/cpu,cpuacct ro,nosuid,nodev,noexec,relatime master:14 - cgroup cgroup rw,cpu,cpuacct\n\
            738 733 0:31 /docker/4f1c /sys/fs/cgroup/memory ro,nosuid,nodev,noexec,relatime master:15 - cgroup cgroup rw,memory\n";
        let with = |limit: &str| {
            bytes_and_by(&[
                ("/proc/self/cgroup", groups),
                ("/proc/self/mountinfo", mounts),
                ("/sys/fs/cgroup/memory/memory.limit_in_bytes", limit),
                ("/sys/fs/cgroup/cpu,cpuacct/memory.limit_in_bytes", "4096\n"),
            ])
        };
        assert_eq!(with("268435456\n"), (256 << 20, ControlGroup));
        assert_eq!(with("9223372036854771712\n"), (MACHINE, Machine));
        let unknown =
            [("/proc/self/cgroup", groups), ("/proc/self/mountinfo", mounts), ("/sys/fs/cgroup/memory/memory.limit_in_bytes", "9223372036854771712\n")];
        assert_eq!(memory_with(&unknown), None, "nor is it one where the machine's is unknown");
    }

    /// A service on a version 1 machine, which mounts version 2 beside it with
    /// no say over memory.
    #[test]
    fn a_groups_limit_in_version_1_holds_below_it() {
        let mounts = "33 32 0:28 / /sys/fs/cgroup/unified rw,nosuid,nodev,noexec,relatime shared:10 - cgroup2 cgroup2 rw,nsdelegate\n\
            40 32 0:35 / /sys/fs/cgroup/memory rw,nosuid,nodev,noexec,relatime shared:16 - cgroup cgroup rw,memory\n";
        let files = [
            ("/proc/self/cgroup", "9:memory:/system.slice/litegen.service\n0::/system.slice/litegen.service\n"),
            ("/proc/self/mountinfo", mounts),
            ("/sys/fs/cgroup/memory/memory.limit_in_bytes", "9223372036854771712\n"),
            ("/sys/fs/cgroup/memory/system.slice/memory.limit_in_bytes", "805306368\n"),
            ("/sys/fs/cgroup/memory/system.slice/litegen.service/memory.limit_in_bytes", "9223372036854771712\n"),
        ];
        assert_eq!(bytes_and_by(&files), (768 << 20, ControlGroup));
    }

    /// A group that isn't below the mounted one is written with `..`, or by a
    /// name the mount doesn't start with. The mounted one is then its own.
    #[test]
    fn a_group_outside_what_is_mounted_is_the_mounted_one() {
        for (group, top) in [("/../neighbour", "/"), ("/docker/4f1c", "/kubepods/pod7/1a2b"), ("/", "/docker/4f1c")] {
            let mounts = format!("99 98 0:26 {top} /sys/fs/cgroup ro,relatime - cgroup2 cgroup rw\n");
            let files = [
                ("/proc/self/cgroup", &*format!("0::{group}\n")),
                ("/proc/self/mountinfo", &*mounts),
                ("/sys/fs/cgroup/memory.max", "314572800\n"),
                ("/sys/fs/neighbour/memory.max", "4096\n"),
            ];
            assert_eq!(bytes_and_by(&files), (300 << 20, ControlGroup), "{group} under {top}");
        }
    }

    #[test]
    fn a_mount_point_with_a_space_is_read_as_it_is() {
        let files = [
            ("/proc/self/cgroup", "0::/a\n"),
            ("/proc/self/mountinfo", "9 8 0:26 / /mnt/two\\040words ro - cgroup2 cgroup rw\n"),
            ("/mnt/two words/a/memory.max", "314572800\n"),
        ];
        assert_eq!(bytes_and_by(&files), (300 << 20, ControlGroup));
        assert_eq!(path_in_mountinfo("/a\\134x2d\\b"), Path::new("/a\\x2d\\b"));
    }

    /// Where these files aren't, nothing is said; where they are, a number.
    #[test]
    fn this_machine_says_what_it_can() {
        let memory = memory();
        assert_eq!(memory.is_some(), cfg!(target_os = "linux"), "Linux always says, and no other: {memory:?}");
        assert!(memory.is_none_or(|memory| memory.bytes > 64 << 20), "{memory:?}");
    }
}
