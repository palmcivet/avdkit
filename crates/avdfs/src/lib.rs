//! File-level operations for AVD metadata.

use std::{
    fmt::Write,
    fs,
    fs::OpenOptions,
    io::{self, Write as IoWrite},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use model::{
    AvdId, CorruptedDevice, CorruptedDeviceCode, DefaultBootMode, Error, ErrorCode, Field, GpuMode,
    HardwareConfig, PackageId, PackageKind, ProfileId, ScreenOrientation, Snapshot, SnapshotId,
};

pub const DEFAULT_BOOT_SNAPSHOT: &str = "default_boot";
const SNAPSHOT_MANIFEST: &str = "snapshot.pb";

static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    Raw(String),
    KeyValue { key: String, value: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IniDocument {
    lines: Vec<Line>,
}

impl IniDocument {
    pub fn parse(input: &str) -> Self {
        let lines = input
            .lines()
            .map(|line| {
                line.split_once('=').map_or_else(
                    || Line::Raw(line.to_owned()),
                    |(key, value)| Line::KeyValue {
                        key: key.to_owned(),
                        value: value.to_owned(),
                    },
                )
            })
            .collect();
        Self { lines }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.lines.iter().find_map(|line| match line {
            Line::KeyValue {
                key: line_key,
                value,
            } if line_key == key => Some(value.as_str()),
            _ => None,
        })
    }

    pub fn set(&mut self, key: &str, value: &str) {
        if let Some(Line::KeyValue {
            value: line_value, ..
        }) = self
            .lines
            .iter_mut()
            .find(|line| matches!(line, Line::KeyValue { key: line_key, .. } if line_key == key))
        {
            *line_value = value.to_owned();
        } else {
            self.lines.push(Line::KeyValue {
                key: key.to_owned(),
                value: value.to_owned(),
            });
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.lines.retain(
            |line| !matches!(line, Line::KeyValue { key: line_key, .. } if line_key == key),
        );
    }

    pub fn render(&self) -> String {
        let mut output = String::new();
        for (index, line) in self.lines.iter().enumerate() {
            if index > 0 {
                output.push('\n');
            }
            match line {
                Line::Raw(value) => output.push_str(value),
                Line::KeyValue { key, value } => {
                    let _ = write!(output, "{key}={value}");
                }
            }
        }
        output
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvdMetadata {
    pub id: AvdId,
    pub ini_path: PathBuf,
    pub directory: PathBuf,
    pub display_name: Option<String>,
    pub profile: Option<ProfileId>,
    pub image: Option<PackageId>,
    pub target: Option<String>,
    pub hardware: HardwareConfig,
    pub default_boot: Option<DefaultBootMode>,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct AvdStore {
    root: PathBuf,
    user_root: PathBuf,
}

impl AvdStore {
    pub fn new(root: impl Into<PathBuf>, user_root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            user_root: user_root.into(),
        }
    }

    pub fn list(&self) -> Result<Vec<AvdMetadata>, Error> {
        Ok(self.scan_internal(true)?.0)
    }

    pub fn list_corrupted(&self) -> Result<Vec<CorruptedDevice>, Error> {
        Ok(self.scan_internal(false)?.1)
    }

    fn scan_internal(
        &self,
        include_size: bool,
    ) -> Result<(Vec<AvdMetadata>, Vec<CorruptedDevice>), Error> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok((Vec::new(), Vec::new()))
            }
            Err(error) => return Err(io_error("read AVD directory", &self.root, error)),
        };
        let mut indexes = entries
            .map(|entry| {
                entry
                    .map(|entry| entry.path())
                    .map_err(|error| io_error("read AVD directory entry", &self.root, error))
            })
            .collect::<Result<Vec<_>, _>>()?;
        indexes.retain(|path| path.extension().and_then(|value| value.to_str()) == Some("ini"));
        indexes.sort();

        let mut devices = Vec::new();
        let mut corrupted = Vec::new();
        for index in indexes {
            let Some(stem) = index.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            let Ok(id) = AvdId::new(stem) else {
                continue;
            };
            match self.inspect_index(id, &index, include_size)? {
                Ok(metadata) => devices.push(metadata),
                Err(entry) => corrupted.push(entry),
            }
        }
        devices.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        corrupted.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        Ok((devices, corrupted))
    }

    pub fn get(&self, id: &AvdId) -> Result<AvdMetadata, Error> {
        match self.inspect(id, false)? {
            Ok(metadata) => Ok(metadata),
            Err(corrupted) => Err(Error::new(ErrorCode::PreconditionFailed, corrupted.message)),
        }
    }

    pub fn get_with_size(&self, id: &AvdId) -> Result<AvdMetadata, Error> {
        match self.inspect(id, true)? {
            Ok(metadata) => Ok(metadata),
            Err(corrupted) => Err(Error::new(ErrorCode::PreconditionFailed, corrupted.message)),
        }
    }

    pub fn inspect(
        &self,
        id: &AvdId,
        include_size: bool,
    ) -> Result<Result<AvdMetadata, CorruptedDevice>, Error> {
        let index = self.root.join(format!("{id}.ini"));
        match fs::metadata(&index) {
            Ok(_) => self.inspect_index(id.clone(), &index, include_size),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Err(Error::new(
                ErrorCode::DeviceNotFound,
                format!("Android virtual device {id} was not found"),
            )),
            Err(error) => Err(io_error("inspect AVD index", &index, error)),
        }
    }

    pub fn has_index(&self, id: &AvdId) -> Result<bool, Error> {
        path_exists(&self.root.join(format!("{id}.ini")))
    }

    pub fn contains_paths(&self, id: &AvdId) -> Result<bool, Error> {
        let index = self.root.join(format!("{id}.ini"));
        let directory = self.root.join(format!("{id}.avd"));
        path_exists(&index).and_then(|index_exists| {
            path_exists(&directory).map(|directory_exists| index_exists || directory_exists)
        })
    }

    pub fn list_snapshots(&self, id: &AvdId) -> Result<Vec<Snapshot>, Error> {
        let metadata = self.get(id)?;
        let snapshots_root = metadata.directory.join("snapshots");
        let entries = match fs::read_dir(&snapshots_root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(io_error(
                    "read AVD snapshots directory",
                    &snapshots_root,
                    error,
                ))
            }
        };

        let mut snapshots = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| {
                io_error("read AVD snapshots directory entry", &snapshots_root, error)
            })?;
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(io_error("inspect AVD snapshot entry", &path, error)),
            };
            if !file_type.is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Ok(snapshot_id) = SnapshotId::new(name) else {
                continue;
            };
            if !path.join(SNAPSHOT_MANIFEST).is_file() {
                continue;
            }
            let Some(size) = directory_size(&path)? else {
                continue;
            };
            snapshots.push(Snapshot {
                id: snapshot_id,
                size_bytes: Field::present(size),
            });
        }
        snapshots.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        Ok(snapshots)
    }

    pub fn has_snapshot(&self, id: &AvdId, snapshot: &SnapshotId) -> Result<bool, Error> {
        let metadata = self.get(id)?;
        Ok(metadata
            .directory
            .join("snapshots")
            .join(snapshot.as_str())
            .join(SNAPSHOT_MANIFEST)
            .is_file())
    }

    pub fn delete_snapshot(&self, id: &AvdId, snapshot: &SnapshotId) -> Result<(), Error> {
        let metadata = self.get(id)?;
        let snapshot_dir = metadata.directory.join("snapshots").join(snapshot.as_str());
        if !snapshot_dir.is_dir() {
            return Err(Error::new(
                ErrorCode::PreconditionFailed,
                format!("snapshot {snapshot} was not found for Android virtual device {id}"),
            ));
        }
        if snapshot.as_str() == DEFAULT_BOOT_SNAPSHOT {
            invalidate_quick_boot_dir(&metadata.directory)
        } else {
            fs::remove_dir_all(&snapshot_dir)
                .map_err(|error| io_error("remove AVD snapshot directory", &snapshot_dir, error))
        }
    }

    pub fn remove_empty_snapshot_dir(
        &self,
        id: &AvdId,
        snapshot: &SnapshotId,
    ) -> Result<(), Error> {
        let metadata = self.get(id)?;
        let _ = fs::remove_dir(metadata.directory.join("snapshots").join(snapshot.as_str()));
        Ok(())
    }

    pub fn invalidate_quick_boot(&self, id: &AvdId) -> Result<(), Error> {
        let metadata = self.get(id)?;
        invalidate_quick_boot_dir(&metadata.directory)
    }

    fn inspect_index(
        &self,
        id: AvdId,
        index_path: &Path,
        include_size: bool,
    ) -> Result<Result<AvdMetadata, CorruptedDevice>, Error> {
        let ini_path = index_path.to_path_buf();
        match fs::metadata(index_path) {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => {
                return Ok(Err(CorruptedDevice {
                    id,
                    ini_path,
                    avd_path: Field::Unavailable,
                    code: CorruptedDeviceCode::InvalidIndex,
                    message: format!("AVD index {} is not a regular file", index_path.display()),
                }));
            }
            Err(error) => return Err(io_error("inspect AVD index", index_path, error)),
        }

        let index = match fs::read_to_string(index_path) {
            Ok(contents) => IniDocument::parse(&contents),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                return Ok(Err(CorruptedDevice {
                    id,
                    ini_path,
                    avd_path: Field::Unavailable,
                    code: CorruptedDeviceCode::InvalidIndex,
                    message: format!("cannot read AVD index {}: {error}", index_path.display()),
                }));
            }
            Err(error) => return Err(io_error("read AVD index", index_path, error)),
        };

        let Some(directory) = self.resolve_directory(&index) else {
            return Ok(Err(CorruptedDevice {
                id,
                ini_path,
                avd_path: Field::Unavailable,
                code: CorruptedDeviceCode::MissingPath,
                message: format!("AVD index {} has no path", index_path.display()),
            }));
        };

        match fs::metadata(&directory) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Ok(Err(CorruptedDevice {
                    id,
                    ini_path,
                    avd_path: Field::present(directory.clone()),
                    code: CorruptedDeviceCode::MissingDirectory,
                    message: format!("AVD path {} is not a directory", directory.display()),
                }));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Err(CorruptedDevice {
                    id,
                    ini_path,
                    avd_path: Field::present(directory.clone()),
                    code: CorruptedDeviceCode::MissingDirectory,
                    message: format!("AVD directory {} does not exist", directory.display()),
                }));
            }
            Err(error) => return Err(io_error("inspect AVD directory", &directory, error)),
        }

        let config_path = directory.join("config.ini");
        let config = match fs::metadata(&config_path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Ok(metadata) if !metadata.is_file() => {
                return Ok(Err(CorruptedDevice {
                    id,
                    ini_path,
                    avd_path: Field::present(directory),
                    code: CorruptedDeviceCode::UnreadableConfig,
                    message: format!("AVD config {} is not a regular file", config_path.display()),
                }));
            }
            Ok(_) => match fs::read_to_string(&config_path) {
                Ok(contents) => Some(IniDocument::parse(&contents)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                    return Ok(Err(CorruptedDevice {
                        id,
                        ini_path,
                        avd_path: Field::present(directory),
                        code: CorruptedDeviceCode::UnreadableConfig,
                        message: format!(
                            "cannot read AVD config {}: {error}",
                            config_path.display()
                        ),
                    }));
                }
                Err(error) => return Err(io_error("read AVD config", &config_path, error)),
            },
            Err(error) => return Err(io_error("inspect AVD config", &config_path, error)),
        };

        Ok(Ok(build_metadata(
            id,
            ini_path,
            directory,
            &index,
            config.as_ref(),
            include_size,
        )))
    }

    fn resolve_directory(&self, index: &IniDocument) -> Option<PathBuf> {
        nonempty(index.get("path")).map(PathBuf::from).or_else(|| {
            nonempty(index.get("path.rel")).map(|relative| self.user_root.join(relative))
        })
    }
}

fn build_metadata(
    id: AvdId,
    ini_path: PathBuf,
    directory: PathBuf,
    index: &IniDocument,
    config: Option<&IniDocument>,
    include_size: bool,
) -> AvdMetadata {
    let display_name = config.and_then(|document| nonempty(document.get("avd.ini.displayname")));
    let profile = config
        .and_then(|document| nonempty(document.get("hw.device.name")))
        .and_then(|value| ProfileId::new(value).ok());
    let image = config
        .and_then(|document| document.get("image.sysdir.1"))
        .and_then(parse_system_image);
    let target = nonempty(index.get("target"))
        .or_else(|| config.and_then(|document| nonempty(document.get("target"))));
    let hardware = config.map_or_else(HardwareConfig::default, parse_hardware);
    let default_boot = config.and_then(parse_default_boot);
    let size_bytes = include_size
        .then(|| directory_size(&directory).ok().flatten())
        .flatten();

    AvdMetadata {
        id,
        ini_path,
        directory,
        display_name,
        profile,
        image,
        target,
        hardware,
        default_boot,
        size_bytes,
    }
}

#[derive(Debug)]
pub struct CreateTransaction {
    root: PathBuf,
    source_id: AvdId,
    target_id: AvdId,
    source_directory: PathBuf,
    target_directory: PathBuf,
    backup_root: Option<PathBuf>,
}

impl CreateTransaction {
    pub fn begin(
        root: impl Into<PathBuf>,
        user_root: impl Into<PathBuf>,
        backup_root: Option<PathBuf>,
        source_id: AvdId,
        target_id: AvdId,
    ) -> Result<Self, Error> {
        let root = root.into();
        let user_root = user_root.into();
        let source_index = root.join(format!("{source_id}.ini"));
        let index = read_ini(&source_index, "read newly created AVD index")?;
        let source_directory = index
            .get("path")
            .map(PathBuf::from)
            .or_else(|| index.get("path.rel").map(|path| user_root.join(path)))
            .ok_or_else(|| {
                Error::new(
                    ErrorCode::PreconditionFailed,
                    format!("new AVD index {} has no path", source_index.display()),
                )
            })?;
        let expected_directory = root.join(format!("{source_id}.avd"));
        if source_directory != expected_directory {
            return Err(Error::new(
                ErrorCode::PreconditionFailed,
                format!(
                    "new AVD directory {} did not match expected path {}",
                    source_directory.display(),
                    expected_directory.display()
                ),
            ));
        }
        let source_config = source_directory.join("config.ini");
        if !source_config.is_file() {
            return Err(Error::new(
                ErrorCode::PreconditionFailed,
                format!("new AVD config {} was not created", source_config.display()),
            ));
        }

        if let Some(backup_root) = &backup_root {
            fs::create_dir_all(backup_root).map_err(|error| {
                io_error("create transaction backup directory", backup_root, error)
            })?;
            let backup_result = fs::copy(&source_index, backup_root.join("index.ini"))
                .map_err(|error| io_error("back up AVD index", &source_index, error))
                .and_then(|_| {
                    fs::copy(&source_config, backup_root.join("config.ini"))
                        .map_err(|error| io_error("back up AVD config", &source_config, error))
                });
            if let Err(error) = backup_result {
                let _ = fs::remove_dir_all(backup_root);
                return Err(error);
            }
        }

        let target_directory = root.join(format!("{target_id}.avd"));
        Ok(Self {
            root,
            source_id,
            target_id,
            source_directory,
            target_directory,
            backup_root,
        })
    }

    pub fn rename(&mut self) -> Result<(), Error> {
        if self.source_id != self.target_id {
            fs::rename(&self.source_directory, &self.target_directory).map_err(|error| {
                io_error(
                    "move temporary AVD directory",
                    &self.source_directory,
                    error,
                )
            })?;
            let source_index = self.source_index();
            if let Err(error) = fs::rename(&source_index, self.target_index()) {
                let _ = fs::rename(&self.target_directory, &self.source_directory);
                return Err(io_error("move temporary AVD index", &source_index, error));
            }
        }

        let mut index = read_ini(&self.target_index(), "read moved AVD index")?;
        index.set("path", &self.target_directory.to_string_lossy());
        if let Some(relative) = index.get("path.rel").map(str::to_owned) {
            let replacement = Path::new(&relative)
                .parent()
                .map_or_else(
                    || PathBuf::from(format!("{}.avd", self.target_id)),
                    |parent| parent.join(format!("{}.avd", self.target_id)),
                )
                .to_string_lossy()
                .into_owned();
            index.set("path.rel", &replacement);
        }
        atomic_write(&self.target_index(), &index.render())?;

        let config_path = self.target_directory.join("config.ini");
        let mut config = read_ini(&config_path, "read moved AVD config")?;
        config.set("AvdId", self.target_id.as_str());
        atomic_write(&config_path, &config.render())
    }

    pub fn set_image(&mut self, image: &PackageId) -> Result<(), Error> {
        let (target, tag, tag_display) = image_values(image)?;
        let config_path = self.target_directory.join("config.ini");
        let mut config = read_ini(&config_path, "read AVD config for image rewrite")?;
        config.set("image.sysdir.1", &format!("{}/", image.render_slash()));
        config.set("tag.id", tag);
        config.set("tag.ids", tag);
        config.set("tag.display", &tag_display);
        config.set("tag.displaynames", &tag_display);
        config.set(
            "PlayStore.enabled",
            if tag.contains("playstore") {
                "true"
            } else {
                "false"
            },
        );
        config.set("target", &target);
        atomic_write(&config_path, &config.render())?;

        let index_path = self.target_index();
        let mut index = read_ini(&index_path, "read AVD index for target rewrite")?;
        index.set("target", &target);
        atomic_write(&index_path, &index.render())?;
        invalidate_quick_boot_dir(&self.target_directory)
    }

    pub fn set_display_name(&mut self, display_name: &str) -> Result<(), Error> {
        let config_path = self.target_directory.join("config.ini");
        let mut config = read_ini(&config_path, "read AVD config for display name rewrite")?;
        config.set("avd.ini.displayname", display_name);
        atomic_write(&config_path, &config.render())
    }

    pub fn set_hardware(&mut self, hardware: &HardwareConfig) -> Result<(), Error> {
        let config_path = self.target_directory.join("config.ini");
        let mut config = read_ini(&config_path, "read AVD config for hardware rewrite")?;
        apply_hardware(&mut config, hardware);
        atomic_write(&config_path, &config.render())
    }

    pub fn compensate(&mut self) -> Result<(), Error> {
        let mut failures = Vec::new();
        for path in [
            self.target_index(),
            self.source_index(),
            self.target_directory.clone(),
            self.source_directory.clone(),
        ] {
            if let Err(error) = remove_path_if_present(&path) {
                failures.push(error.message);
            }
        }
        if let Some(backup_root) = &self.backup_root {
            if let Err(error) = remove_path_if_present(backup_root) {
                failures.push(error.message);
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(Error::new(ErrorCode::Internal, failures.join("; ")))
        }
    }

    pub fn commit(&mut self) -> Result<(), Error> {
        if let Some(backup_root) = &self.backup_root {
            remove_path_if_present(backup_root)?;
        }
        Ok(())
    }

    fn source_index(&self) -> PathBuf {
        self.root.join(format!("{}.ini", self.source_id))
    }

    fn target_index(&self) -> PathBuf {
        self.root.join(format!("{}.ini", self.target_id))
    }
}

const RUNTIME_STATE_ENTRIES: &[&str] = &[
    "snapshots",
    "tmpAdbCmds",
    "hardware-qemu.ini",
    "emulator-user.ini",
    "emu-launch-params.txt",
    "bootcompleted.ini",
    "snapshot.trace",
    "read-snapshot.txt",
    "AVD.conf",
];

pub fn apply_hardware(config: &mut IniDocument, hardware: &HardwareConfig) {
    let existing = parse_hardware(config);
    if let Some(ram_mib) = hardware.ram_mib {
        if existing.ram_mib != Some(ram_mib) {
            config.set("hw.ramSize", &ram_mib.to_string());
        }
    }
    if let Some(cpu_count) = hardware.cpu_count {
        if existing.cpu_count != Some(cpu_count) {
            config.set("hw.cpu.ncore", &cpu_count.to_string());
        }
    }
    if let Some(width) = hardware.screen_width {
        if existing.screen_width != Some(width) {
            config.set("hw.lcd.width", &width.to_string());
        }
    }
    if let Some(height) = hardware.screen_height {
        if existing.screen_height != Some(height) {
            config.set("hw.lcd.height", &height.to_string());
        }
    }
    if let Some(density) = hardware.screen_density {
        if existing.screen_density != Some(density) {
            config.set("hw.lcd.density", &density.to_string());
        }
    }
    if let Some(orientation) = hardware.orientation {
        if existing.orientation != Some(orientation) {
            config.set("hw.initialOrientation", orientation.as_ini_str());
        }
    }
    if let Some(storage_mib) = hardware.storage_mib {
        if existing.storage_mib != Some(storage_mib) {
            config.set("disk.dataPartition.size", &format!("{storage_mib}M"));
        }
    }
    if let Some(sdcard_mib) = hardware.sdcard_mib {
        if sdcard_mib == 0 {
            config.set("hw.sdCard", "no");
            config.remove("sdcard.size");
        } else if existing.sdcard_mib != Some(sdcard_mib)
            || parse_ini_bool(config.get("hw.sdCard")) != Some(true)
        {
            config.set("hw.sdCard", "yes");
            config.set("sdcard.size", &format!("{sdcard_mib}M"));
        }
    }
    if let Some(vm_heap_mib) = hardware.vm_heap_mib {
        if existing.vm_heap_mib != Some(vm_heap_mib) {
            config.set("vm.heapSize", &vm_heap_mib.to_string());
        }
    }
    if let Some(gpu_mode) = hardware.gpu_mode {
        let (enabled, mode) = gpu_mode.ini_values();
        if existing.gpu_mode != Some(gpu_mode)
            || parse_ini_bool(config.get("hw.gpu.enabled")).is_none()
        {
            config.set("hw.gpu.enabled", enabled);
            config.set("hw.gpu.mode", mode);
        }
    }
    if let Some(device_frame) = hardware.device_frame {
        if existing.device_frame != Some(device_frame) {
            config.set("showDeviceFrame", if device_frame { "yes" } else { "no" });
        }
    }
}

pub fn apply_default_boot(config: &mut IniDocument, mode: DefaultBootMode) {
    let (cold, fast, chosen) = mode.ini_values();
    config.set("fastboot.forceColdBoot", cold);
    config.set("fastboot.forceFastBoot", fast);
    config.set("fastboot.forceChosenSnapshotBoot", chosen);
}

pub fn parse_hardware(config: &IniDocument) -> HardwareConfig {
    let orientation = match config
        .get("hw.initialOrientation")
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("portrait") => Some(ScreenOrientation::Portrait),
        Some("landscape") => Some(ScreenOrientation::Landscape),
        _ => None,
    };

    let sdcard_mib = match parse_ini_bool(config.get("hw.sdCard")) {
        Some(false) => Some(0),
        _ => parse_size_mib(config.get("sdcard.size"), true),
    };

    let gpu_mode = match parse_ini_bool(config.get("hw.gpu.enabled")) {
        Some(false) => Some(GpuMode::Off),
        _ => match config
            .get("hw.gpu.mode")
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("auto") => Some(GpuMode::Auto),
            Some("host") => Some(GpuMode::Host),
            Some("swiftshader_indirect" | "swiftshader" | "mesa" | "guest") => {
                Some(GpuMode::Software)
            }
            Some("off") => Some(GpuMode::Off),
            _ => None,
        },
    };

    HardwareConfig {
        ram_mib: parse_size_mib(config.get("hw.ramSize"), false),
        cpu_count: parse_positive_u32(config.get("hw.cpu.ncore")),
        screen_width: parse_positive_u32(config.get("hw.lcd.width")),
        screen_height: parse_positive_u32(config.get("hw.lcd.height")),
        screen_density: parse_positive_u32(config.get("hw.lcd.density")),
        orientation,
        storage_mib: parse_size_mib(config.get("disk.dataPartition.size"), true),
        sdcard_mib,
        vm_heap_mib: parse_size_mib(config.get("vm.heapSize"), false),
        gpu_mode,
        device_frame: parse_ini_bool(config.get("showDeviceFrame")),
    }
}

pub fn parse_default_boot(config: &IniDocument) -> Option<DefaultBootMode> {
    if parse_ini_bool(config.get("fastboot.forceChosenSnapshotBoot")) == Some(true) {
        return None;
    }
    if parse_ini_bool(config.get("fastboot.forceColdBoot")) == Some(true) {
        return Some(DefaultBootMode::Cold);
    }
    let fast_boot = parse_ini_bool(config.get("fastboot.forceFastBoot"));
    if fast_boot == Some(true)
        || (fast_boot.is_none()
            && parse_ini_bool(config.get("fastboot.forceColdBoot")) == Some(false))
    {
        return Some(DefaultBootMode::Quick);
    }
    None
}

fn parse_positive_u32(value: Option<&str>) -> Option<u32> {
    value?.trim().parse::<u32>().ok().filter(|&n| n > 0)
}

fn parse_ini_bool(value: Option<&str>) -> Option<bool> {
    match value?.trim().to_ascii_lowercase().as_str() {
        "yes" | "true" | "1" => Some(true),
        "no" | "false" | "0" => Some(false),
        _ => None,
    }
}

fn parse_size_mib(value: Option<&str>, default_unit_bytes: bool) -> Option<u32> {
    let trimmed = value?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let split = trimmed
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(trimmed.len());
    let number = trimmed[..split].parse::<u64>().ok()?;
    let suffix = trimmed[split..].trim().to_ascii_lowercase();
    let mib = match suffix.as_str() {
        "" => {
            if default_unit_bytes {
                number / (1024 * 1024)
            } else {
                number
            }
        }
        "b" => number / (1024 * 1024),
        "k" | "kb" | "kib" => number / 1024,
        "m" | "mb" | "mib" => number,
        "g" | "gb" | "gib" => number.checked_mul(1024)?,
        "t" | "tb" | "tib" => number.checked_mul(1024 * 1024)?,
        _ => return None,
    };
    u32::try_from(mib).ok().filter(|&n| n > 0)
}

#[derive(Debug)]
pub struct EditTransaction {
    avd_directory: PathBuf,
    config_path: PathBuf,
    backup_root: PathBuf,
    hardware_changed: bool,
}

impl EditTransaction {
    pub fn begin(
        root: impl Into<PathBuf>,
        user_root: impl Into<PathBuf>,
        backup_root: impl Into<PathBuf>,
        id: AvdId,
    ) -> Result<Self, Error> {
        let root = root.into();
        let user_root = user_root.into();
        let backup_root = backup_root.into();
        let metadata = AvdStore::new(&root, &user_root).get(&id)?;
        let avd_directory = metadata.directory;
        let config_path = avd_directory.join("config.ini");
        if !config_path.is_file() {
            return Err(Error::new(
                ErrorCode::PreconditionFailed,
                format!("AVD config {} does not exist", config_path.display()),
            ));
        }
        fs::create_dir_all(&backup_root).map_err(|error| {
            io_error(
                "create edit transaction backup directory",
                &backup_root,
                error,
            )
        })?;
        if let Err(error) = fs::copy(&config_path, backup_root.join("config.ini"))
            .map_err(|error| io_error("back up AVD config", &config_path, error))
        {
            let _ = fs::remove_dir_all(&backup_root);
            return Err(error);
        }
        Ok(Self {
            avd_directory,
            config_path,
            backup_root,
            hardware_changed: false,
        })
    }

    pub fn set_display_name(&mut self, display_name: &str) -> Result<(), Error> {
        let mut config = read_ini(&self.config_path, "read AVD config for display name edit")?;
        config.set("avd.ini.displayname", display_name);
        atomic_write(&self.config_path, &config.render())
    }

    pub fn set_hardware(&mut self, hardware: &HardwareConfig) -> Result<(), Error> {
        let mut config = read_ini(&self.config_path, "read AVD config for hardware edit")?;
        let before = config.render();
        apply_hardware(&mut config, hardware);
        let rendered = config.render();
        atomic_write(&self.config_path, &rendered)?;
        if rendered != before {
            self.hardware_changed = true;
        }
        Ok(())
    }

    pub fn set_default_boot(&mut self, mode: DefaultBootMode) -> Result<(), Error> {
        let mut config = read_ini(&self.config_path, "read AVD config for boot mode edit")?;
        apply_default_boot(&mut config, mode);
        atomic_write(&self.config_path, &config.render())
    }

    pub fn compensate(&mut self) -> Result<(), Error> {
        let mut failures = Vec::new();
        match fs::read_to_string(self.backup_root.join("config.ini")) {
            Ok(config) => {
                if let Err(error) = atomic_write(&self.config_path, &config) {
                    failures.push(error.message);
                }
            }
            Err(error) => {
                failures.push(io_error("read AVD config backup", &self.backup_root, error).message)
            }
        }
        if let Err(error) = remove_path_if_present(&self.backup_root) {
            failures.push(error.message);
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(Error::new(ErrorCode::Internal, failures.join("; ")))
        }
    }

    pub fn commit(&mut self) -> Result<(), Error> {
        if self.hardware_changed {
            invalidate_quick_boot_dir(&self.avd_directory)?;
        }
        remove_path_if_present(&self.backup_root)
    }
}

#[derive(Debug)]
pub struct MoveTransaction {
    root: PathBuf,
    user_root: PathBuf,
    source_id: AvdId,
    target_id: AvdId,
    source_directory: PathBuf,
    target_directory: PathBuf,
    backup_root: PathBuf,
    directory_attempted: bool,
    directory_moved: bool,
    index_moved: bool,
}

impl MoveTransaction {
    pub fn begin(
        root: impl Into<PathBuf>,
        user_root: impl Into<PathBuf>,
        backup_root: impl Into<PathBuf>,
        source_id: AvdId,
        new_id: Option<AvdId>,
        target_directory: Option<PathBuf>,
    ) -> Result<Self, Error> {
        let root = root.into();
        let user_root = user_root.into();
        let backup_root = backup_root.into();
        let metadata = AvdStore::new(&root, &user_root).get(&source_id)?;
        let source_directory = metadata.directory;
        let source_index = root.join(format!("{source_id}.ini"));
        let source_config = source_directory.join("config.ini");
        if !source_config.is_file() {
            return Err(Error::new(
                ErrorCode::PreconditionFailed,
                format!("AVD config {} does not exist", source_config.display()),
            ));
        }

        let target_id = new_id.unwrap_or_else(|| source_id.clone());
        let target_directory = match target_directory {
            Some(dir) => dir,
            None if target_id != source_id
                && source_directory == root.join(format!("{source_id}.avd")) =>
            {
                root.join(format!("{target_id}.avd"))
            }
            None => source_directory.clone(),
        };
        validate_non_overlapping_directories(&source_directory, &target_directory)?;

        fs::create_dir_all(&backup_root).map_err(|error| {
            io_error(
                "create move transaction backup directory",
                &backup_root,
                error,
            )
        })?;
        let backup_result = fs::copy(&source_index, backup_root.join("index.ini"))
            .map_err(|error| io_error("back up AVD index", &source_index, error))
            .and_then(|_| {
                fs::copy(&source_config, backup_root.join("config.ini"))
                    .map_err(|error| io_error("back up AVD config", &source_config, error))
            });
        if let Err(error) = backup_result {
            let _ = fs::remove_dir_all(&backup_root);
            return Err(error);
        }

        Ok(Self {
            root,
            user_root,
            source_id,
            target_id,
            source_directory,
            target_directory,
            backup_root,
            directory_attempted: false,
            directory_moved: false,
            index_moved: false,
        })
    }

    pub fn target_id(&self) -> &AvdId {
        &self.target_id
    }

    pub fn target_directory(&self) -> &Path {
        &self.target_directory
    }

    pub fn relocate(&mut self) -> Result<(), Error> {
        if self.target_directory != self.source_directory {
            if let Some(parent) = self.target_directory.parent() {
                fs::create_dir_all(parent).map_err(|error| {
                    io_error("create target AVD parent directory", parent, error)
                })?;
            }
            self.directory_attempted = true;
            move_directory(&self.source_directory, &self.target_directory)?;
            self.directory_moved = true;
        }
        if self.target_id != self.source_id {
            let source_index = self.source_index();
            let target_index = self.target_index();
            fs::rename(&source_index, &target_index)
                .map_err(|error| io_error("rename AVD index", &source_index, error))?;
            self.index_moved = true;
        }
        Ok(())
    }

    pub fn rewrite_metadata(&mut self) -> Result<(), Error> {
        let target_index = self.target_index();
        let mut index = read_ini(&target_index, "read moved AVD index")?;
        index.set("path", &self.target_directory.to_string_lossy());
        if let Ok(relative) = self.target_directory.strip_prefix(&self.user_root) {
            index.set("path.rel", &relative.to_string_lossy());
        } else {
            index.remove("path.rel");
        }
        atomic_write(&target_index, &index.render())?;

        let config_path = self.target_directory.join("config.ini");
        let mut config = read_ini(&config_path, "read moved AVD config")?;
        config.set("AvdId", self.target_id.as_str());
        if self.target_directory != self.source_directory {
            rewrite_internal_paths(&mut config, &self.source_directory, &self.target_directory);
        }
        atomic_write(&config_path, &config.render())
    }

    pub fn compensate(&mut self) -> Result<(), Error> {
        let mut failures = Vec::new();
        if self.target_directory != self.source_directory {
            if self.directory_moved
                || (self.directory_attempted
                    && self.target_directory.join("config.ini").is_file()
                    && !self.source_directory.join("config.ini").is_file())
            {
                if let Err(error) = remove_path_if_present(&self.source_directory) {
                    failures.push(error.message);
                } else if let Err(error) =
                    move_directory(&self.target_directory, &self.source_directory)
                {
                    failures.push(error.message);
                }
            } else if self.directory_attempted && self.target_directory.exists() {
                if let Err(error) = remove_path_if_present(&self.target_directory) {
                    failures.push(error.message);
                }
            }
        }
        if let Ok(index) = fs::read_to_string(self.backup_root.join("index.ini")) {
            if let Err(error) = atomic_write(&self.source_index(), &index) {
                failures.push(error.message);
            }
        }
        if self.index_moved {
            if let Err(error) = remove_path_if_present(&self.target_index()) {
                failures.push(error.message);
            }
        }
        let source_config = self.source_directory.join("config.ini");
        if source_config.parent().is_some_and(Path::is_dir) {
            if let Ok(config) = fs::read_to_string(self.backup_root.join("config.ini")) {
                if let Err(error) = atomic_write(&source_config, &config) {
                    failures.push(error.message);
                }
            }
        }
        if let Err(error) = remove_path_if_present(&self.backup_root) {
            failures.push(error.message);
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(Error::new(ErrorCode::Internal, failures.join("; ")))
        }
    }

    pub fn commit(&mut self) -> Result<(), Error> {
        remove_path_if_present(&self.backup_root)
    }

    fn source_index(&self) -> PathBuf {
        self.root.join(format!("{}.ini", self.source_id))
    }

    fn target_index(&self) -> PathBuf {
        self.root.join(format!("{}.ini", self.target_id))
    }
}

#[derive(Debug)]
pub struct DuplicateTransaction {
    root: PathBuf,
    user_root: PathBuf,
    source_index: PathBuf,
    source_directory: PathBuf,
    target_id: AvdId,
    target_index: PathBuf,
    target_directory: PathBuf,
}

impl DuplicateTransaction {
    pub fn begin(
        root: impl Into<PathBuf>,
        user_root: impl Into<PathBuf>,
        source_id: AvdId,
        target_id: AvdId,
    ) -> Result<Self, Error> {
        let root = root.into();
        let user_root = user_root.into();
        let metadata = AvdStore::new(&root, &user_root).get(&source_id)?;
        let source_directory = metadata.directory;
        let source_index = root.join(format!("{source_id}.ini"));
        let source_config = source_directory.join("config.ini");
        if !source_config.is_file() {
            return Err(Error::new(
                ErrorCode::PreconditionFailed,
                format!(
                    "source AVD config {} does not exist",
                    source_config.display()
                ),
            ));
        }
        let target_index = root.join(format!("{target_id}.ini"));
        let target_directory = root.join(format!("{target_id}.avd"));
        validate_non_overlapping_directories(&source_directory, &target_directory)?;
        Ok(Self {
            root,
            user_root,
            source_index,
            source_directory,
            target_id,
            target_index,
            target_directory,
        })
    }

    pub fn copy_files(&mut self) -> Result<(), Error> {
        self.copy_files_with_cancel(|| false)
    }

    pub fn copy_files_with_cancel<F>(&mut self, is_cancelled: F) -> Result<(), Error>
    where
        F: Fn() -> bool,
    {
        if is_cancelled() {
            return Err(Error::new(ErrorCode::Cancelled, "operation cancelled"));
        }
        fs::copy(&self.source_index, &self.target_index)
            .map_err(|error| io_error("copy AVD index", &self.source_index, error))?;
        copy_directory_entries(
            &self.source_directory,
            &self.target_directory,
            &is_cancelled,
            true,
            true,
        )
    }

    pub fn clean_runtime_state(&mut self) -> Result<(), Error> {
        for relative in RUNTIME_STATE_ENTRIES {
            remove_path_if_present(&self.target_directory.join(relative))?;
        }
        remove_lock_files_recursive(&self.target_directory)
    }

    pub fn rewrite_metadata(&mut self, display_name: &str) -> Result<(), Error> {
        let mut index = read_ini(&self.target_index, "read duplicated AVD index")?;
        index.set("path", &self.target_directory.to_string_lossy());
        if let Ok(relative) = self.target_directory.strip_prefix(&self.user_root) {
            index.set("path.rel", &relative.to_string_lossy());
        } else {
            index.remove("path.rel");
        }
        atomic_write(&self.target_index, &index.render())?;

        let config_path = self.target_directory.join("config.ini");
        let mut config = read_ini(&config_path, "read duplicated AVD config")?;
        config.set("AvdId", self.target_id.as_str());
        config.set("avd.ini.displayname", display_name);
        rewrite_internal_paths(&mut config, &self.source_directory, &self.target_directory);
        atomic_write(&config_path, &config.render())
    }

    pub fn compensate(&mut self) -> Result<(), Error> {
        remove_created_artifacts(&self.root, &self.target_id)
    }
}

fn validate_non_overlapping_directories(source: &Path, target: &Path) -> Result<(), Error> {
    if source != target && (target.starts_with(source) || source.starts_with(target)) {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            format!(
                "target AVD directory {} must not overlap source directory {}",
                target.display(),
                source.display()
            ),
        ));
    }
    Ok(())
}

fn rewrite_internal_paths(
    config: &mut IniDocument,
    source_directory: &Path,
    target_directory: &Path,
) {
    for key in ["sdcard.path", "data.path", "skin.path"] {
        if let Some(existing) = config.get(key).map(str::to_owned) {
            if let Ok(relative) = Path::new(&existing).strip_prefix(source_directory) {
                config.set(key, &target_directory.join(relative).to_string_lossy());
            }
        }
    }
}

fn move_directory(source: &Path, target: &Path) -> Result<(), Error> {
    match fs::rename(source, target) {
        Ok(()) => Ok(()),
        Err(error) if platform::is_cross_device_error(&error) => {
            if let Err(copy_error) = copy_directory_entries(source, target, &|| false, false, true)
            {
                let _ = remove_path_if_present(target);
                return Err(copy_error);
            }
            // Remove source/config.ini first so crash recovery can distinguish a completed
            // target copy (whose source teardown was interrupted) from an incomplete copy.
            let _ = remove_path_if_present(&source.join("config.ini"));
            fs::remove_dir_all(source)
                .map_err(|error| io_error("remove moved source AVD directory", source, error))
        }
        Err(error) => Err(io_error("move AVD directory", source, error)),
    }
}

fn copy_directory_entries(
    source: &Path,
    target: &Path,
    is_cancelled: &dyn Fn() -> bool,
    skip_runtime_state: bool,
    is_root: bool,
) -> Result<(), Error> {
    if is_cancelled() {
        return Err(Error::new(ErrorCode::Cancelled, "operation cancelled"));
    }
    fs::create_dir_all(target)
        .map_err(|error| io_error("create target AVD directory", target, error))?;
    let entries = fs::read_dir(source)
        .map_err(|error| io_error("read source AVD directory", source, error))?;
    let mut deferred_root_config: Option<(PathBuf, PathBuf)> = None;
    for entry in entries {
        if is_cancelled() {
            return Err(Error::new(ErrorCode::Cancelled, "operation cancelled"));
        }
        let entry = entry.map_err(|error| io_error("read AVD directory entry", source, error))?;
        let file_name = entry.file_name();
        if let Some(name) = file_name.to_str() {
            if skip_runtime_state {
                if is_root && RUNTIME_STATE_ENTRIES.contains(&name) {
                    continue;
                }
                if name.ends_with(".lock") {
                    continue;
                }
            }
            if is_root && name == "config.ini" {
                deferred_root_config = Some((entry.path(), target.join(&file_name)));
                continue;
            }
        }
        let path = entry.path();
        let dest = target.join(&file_name);
        let file_type = entry
            .file_type()
            .map_err(|error| io_error("inspect AVD directory entry", &path, error))?;
        if file_type.is_symlink() {
            platform::copy_symlink(&path, &dest)
                .map_err(|error| io_error("copy AVD symlink", &path, error))?;
        } else if file_type.is_dir() {
            copy_directory_entries(&path, &dest, is_cancelled, skip_runtime_state, false)?;
        } else if file_type.is_file() {
            fs::copy(&path, &dest).map_err(|error| io_error("copy AVD file", &path, error))?;
        }
    }
    if let Some((config_src, config_dest)) = deferred_root_config {
        if is_cancelled() {
            return Err(Error::new(ErrorCode::Cancelled, "operation cancelled"));
        }
        fs::copy(&config_src, &config_dest)
            .map_err(|error| io_error("copy AVD file", &config_src, error))?;
    }
    Ok(())
}

fn remove_lock_files_recursive(directory: &Path) -> Result<(), Error> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(io_error(
                "read AVD directory for lock cleanup",
                directory,
                error,
            ))
        }
    };
    for entry in entries {
        let entry = entry.map_err(|error| io_error("read AVD entry", directory, error))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|error| io_error("inspect AVD entry", &path, error))?;
        if file_type.is_dir() {
            remove_lock_files_recursive(&path)?;
        } else if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".lock"))
        {
            remove_path_if_present(&path)?;
        }
    }
    Ok(())
}

pub fn remove_created_artifacts(root: &Path, id: &AvdId) -> Result<(), Error> {
    let mut failures = Vec::new();
    for path in [
        root.join(format!("{id}.ini")),
        root.join(format!("{id}.avd")),
    ] {
        if let Err(error) = remove_path_if_present(&path) {
            failures.push(error.message);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(Error::new(ErrorCode::Internal, failures.join("; ")))
    }
}

pub fn recover_interrupted_create(
    avd_root: &Path,
    backup_root: Option<&Path>,
    source_id: &AvdId,
    target_id: &AvdId,
) -> Result<(), Error> {
    let mut failures = Vec::new();
    if let Err(error) = remove_created_artifacts(avd_root, target_id) {
        failures.push(error.message);
    }
    if source_id != target_id {
        if let Err(error) = remove_created_artifacts(avd_root, source_id) {
            failures.push(error.message);
        }
    }
    if let Some(backup_root) = backup_root {
        if let Err(error) = remove_path_if_present(backup_root) {
            failures.push(error.message);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(Error::new(ErrorCode::Internal, failures.join("; ")))
    }
}

pub fn recover_interrupted_edit(
    avd_root: &Path,
    user_root: &Path,
    backup_root: &Path,
    id: &AvdId,
) -> Result<(), Error> {
    let backup_config = backup_root.join("config.ini");
    if backup_config.is_file() {
        if let Ok(metadata) = AvdStore::new(avd_root, user_root).get(id) {
            let contents = fs::read_to_string(&backup_config)
                .map_err(|error| io_error("read edit backup config", &backup_config, error))?;
            atomic_write(&metadata.directory.join("config.ini"), &contents)?;
        }
    }
    remove_path_if_present(backup_root)
}

pub fn recover_interrupted_move(
    avd_root: &Path,
    user_root: &Path,
    backup_root: &Path,
    source_id: &AvdId,
    new_id: Option<&AvdId>,
    target_directory: Option<&Path>,
) -> Result<(), Error> {
    let source_index = avd_root.join(format!("{source_id}.ini"));
    let backup_index_path = backup_root.join("index.ini");
    if backup_index_path.is_file() {
        let index_contents = fs::read_to_string(&backup_index_path)
            .map_err(|error| io_error("read move backup index", &backup_index_path, error))?;
        let index_doc = IniDocument::parse(&index_contents);
        let original_dir = index_doc
            .get("path")
            .map(PathBuf::from)
            .or_else(|| index_doc.get("path.rel").map(|rel| user_root.join(rel)));
        if let Some(original_dir) = original_dir {
            let candidate_moved_dir = target_directory.map(Path::to_path_buf).or_else(|| {
                new_id
                    .filter(|id| {
                        *id != source_id
                            && original_dir == avd_root.join(format!("{source_id}.avd"))
                    })
                    .map(|id| avd_root.join(format!("{id}.avd")))
            });
            if let Some(moved_dir) = candidate_moved_dir {
                if moved_dir != original_dir {
                    let original_has_config = original_dir.join("config.ini").is_file();
                    let moved_has_config = moved_dir.join("config.ini").is_file();
                    if moved_has_config && !original_has_config {
                        remove_path_if_present(&original_dir)?;
                        move_directory(&moved_dir, &original_dir)?;
                    } else if original_has_config && moved_dir.exists() {
                        remove_path_if_present(&moved_dir)?;
                    }
                }
            }
            if original_dir.is_dir() {
                let backup_config_path = backup_root.join("config.ini");
                if backup_config_path.is_file() {
                    let config_contents =
                        fs::read_to_string(&backup_config_path).map_err(|error| {
                            io_error("read move backup config", &backup_config_path, error)
                        })?;
                    atomic_write(&original_dir.join("config.ini"), &config_contents)?;
                }
            }
        }
        atomic_write(&source_index, &index_contents)?;
        if let Some(new_id) = new_id {
            if new_id != source_id {
                remove_path_if_present(&avd_root.join(format!("{new_id}.ini")))?;
            }
        }
    } else if let Some(new_id) = new_id {
        if new_id != source_id {
            let target_index = avd_root.join(format!("{new_id}.ini"));
            if target_index.is_file() && !source_index.exists() {
                fs::rename(&target_index, &source_index)
                    .map_err(|error| io_error("restore moved AVD index", &target_index, error))?;
            }
        }
    }
    remove_path_if_present(backup_root)
}

pub fn invalidate_quick_boot_dir(avd_directory: &Path) -> Result<(), Error> {
    remove_path_if_present(&avd_directory.join("snapshots").join(DEFAULT_BOOT_SNAPSHOT))?;
    remove_path_if_present(&avd_directory.join("read-snapshot.txt"))?;
    remove_path_if_present(&avd_directory.join("snapshot.trace"))
}

fn directory_size(directory: &Path) -> Result<Option<u64>, Error> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error("read directory", directory, error)),
    };
    let mut total = 0_u64;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io_error("read directory entry", directory, error)),
        };
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io_error("inspect directory entry", &path, error)),
        };
        if file_type.is_dir() {
            if let Some(nested) = directory_size(&path)? {
                total = total.saturating_add(nested);
            }
        } else if file_type.is_file() {
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(io_error("read file metadata", &path, error)),
            };
            total = total.saturating_add(metadata.len());
        }
    }
    Ok(Some(total))
}

fn read_ini(path: &Path, action: &str) -> Result<IniDocument, Error> {
    fs::read_to_string(path)
        .map(|contents| IniDocument::parse(&contents))
        .map_err(|error| io_error(action, path, error))
}

fn image_values(image: &PackageId) -> Result<(String, &str, String), Error> {
    if image.kind != PackageKind::SystemImage {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "device image must be a system image",
        ));
    }
    let api = image
        .api
        .as_deref()
        .ok_or_else(|| Error::new(ErrorCode::InvalidInput, "device image API is missing"))?;
    let tag = image
        .tag
        .as_deref()
        .ok_or_else(|| Error::new(ErrorCode::InvalidInput, "device image tag is missing"))?;
    if image.abi.is_none() {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "device image ABI is missing",
        ));
    }
    let target = if api.starts_with("android-") {
        api.to_owned()
    } else {
        format!("android-{api}")
    };
    let display = match tag {
        "google_apis_playstore" => "Google Play".into(),
        "google_apis" => "Google APIs".into(),
        "default" => "Default Android System Image".into(),
        _ => tag
            .split('_')
            .map(|part| {
                let mut characters = part.chars();
                characters.next().map_or_else(String::new, |first| {
                    first.to_uppercase().collect::<String>() + characters.as_str()
                })
            })
            .collect::<Vec<_>>()
            .join(" "),
    };
    Ok((target, tag, display))
}

fn atomic_write(path: &Path, contents: &str) -> Result<(), Error> {
    let parent = path.parent().ok_or_else(|| {
        Error::new(
            ErrorCode::Internal,
            format!("file {} has no parent directory", path.display()),
        )
    })?;
    let temporary = parent.join(format!(
        ".{}.{}.tmp",
        model::PRODUCT_NAME,
        NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| io_error("create temporary AVD file", &temporary, error))?;
        file.write_all(contents.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|error| io_error("write temporary AVD file", &temporary, error))?;
        fs::rename(&temporary, path).map_err(|error| io_error("replace AVD file", path, error))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn path_exists(path: &Path) -> Result<bool, Error> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error("inspect AVD path", path, error)),
    }
}

pub fn remove_path_if_present(path: &Path) -> Result<(), Error> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => {
            fs::remove_dir_all(path).map_err(|error| io_error("remove AVD directory", path, error))
        }
        Ok(_) => fs::remove_file(path).map_err(|error| io_error("remove AVD file", path, error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error("inspect AVD path for removal", path, error)),
    }
}

fn nonempty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn parse_system_image(value: &str) -> Option<PackageId> {
    let segments = value
        .trim()
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>();
    let start = segments
        .iter()
        .position(|segment| *segment == "system-images")?;
    let image = &segments[start..];
    if image.len() < 4 {
        return None;
    }
    Some(PackageId {
        kind: PackageKind::SystemImage,
        api: Some(image[1].strip_prefix("android-").unwrap_or(image[1]).into()),
        tag: Some(image[2].into()),
        abi: Some(image[3].into()),
        qualifier: (image.len() > 4).then(|| image[4..].join("/")),
    })
}

fn io_error(action: &str, path: &Path, error: io::Error) -> Error {
    Error::new(
        ErrorCode::Internal,
        format!("{action} {}: {error}", path.display()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ROOT: AtomicU64 = AtomicU64::new(1);

    fn temp_root() -> PathBuf {
        std::env::temp_dir().join(format!(
            "avd-store-{}-{}",
            std::process::id(),
            NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn test_id(suffix: &str) -> String {
        format!("{}{suffix}", model::test_avd_prefix())
    }

    #[test]
    fn preserves_unknown_lines_and_values_containing_equals() {
        let mut document = IniDocument::parse("# comment\npath=/tmp/a=b\nunknown=value");
        assert_eq!(document.get("path"), Some("/tmp/a=b"));
        document.set("path", "/tmp/changed");
        document.set("new", "value");
        assert_eq!(
            document.render(),
            "# comment\npath=/tmp/changed\nunknown=value\nnew=value"
        );
    }

    #[test]
    fn follows_index_path_and_reads_public_metadata() {
        let root = temp_root();
        let device_id = test_id("phone");
        let directory = root.join("elsewhere/device");
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            root.join(format!("{device_id}.ini")),
            format!("path={}\ntarget=android-36\n", directory.display()),
        )
        .unwrap();
        fs::write(
            directory.join("config.ini"),
            "avd.ini.displayname=Test Phone\n\
             hw.device.name=medium_phone\n\
             image.sysdir.1=system-images/android-36/google_apis/arm64-v8a/\n",
        )
        .unwrap();

        let device = AvdStore::new(&root, &root)
            .get(&AvdId::new(&device_id).unwrap())
            .unwrap();
        assert_eq!(device.id.as_str(), device_id);
        assert_eq!(device.directory, directory);
        assert_eq!(device.display_name.as_deref(), Some("Test Phone"));
        assert_eq!(
            device.profile.as_ref().map(ProfileId::as_str),
            Some("medium_phone")
        );
        assert_eq!(
            device.image.as_ref().map(PackageId::render_slash),
            Some("system-images/android-36/google_apis/arm64-v8a".into())
        );
        assert_eq!(device.target.as_deref(), Some("android-36"));

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn list_is_sorted_and_missing_root_is_empty() {
        let root = temp_root();
        assert!(AvdStore::new(&root, &root).list().unwrap().is_empty());
        fs::create_dir_all(&root).unwrap();
        for suffix in ["z", "a"] {
            let id = test_id(suffix);
            let directory = root.join(format!("{id}.avd"));
            fs::create_dir_all(&directory).unwrap();
            fs::write(
                root.join(format!("{id}.ini")),
                format!("path={}\n", directory.display()),
            )
            .unwrap();
        }
        fs::write(root.join("unrelated.txt"), "ignored").unwrap();

        let devices = AvdStore::new(&root, &root).list().unwrap();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].id.as_str(), test_id("a"));
        assert_eq!(devices[1].id.as_str(), test_id("z"));

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_device_has_a_stable_error() {
        let root = temp_root();
        let id = AvdId::new(test_id("missing")).unwrap();
        let error = AvdStore::new(&root, &root).get(&id).unwrap_err();
        assert_eq!(error.code, ErrorCode::DeviceNotFound);
    }

    #[test]
    fn index_without_a_path_fails_precondition() {
        let root = temp_root();
        let id = AvdId::new(test_id("broken")).unwrap();
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(format!("{id}.ini")), "target=android-36\n").unwrap();

        let error = AvdStore::new(&root, &root).get(&id).unwrap_err();
        assert_eq!(error.code, ErrorCode::PreconditionFailed);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resolves_relative_paths_from_the_android_user_directory() {
        let base = temp_root();
        let avd_root = base.join("custom-avd-home");
        let user_root = base.join("android-user-home");
        let device_id = test_id("relative");
        let directory = user_root.join("avd/relative.avd");
        fs::create_dir_all(&avd_root).unwrap();
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            avd_root.join(format!("{device_id}.ini")),
            "path.rel=avd/relative.avd\n",
        )
        .unwrap();
        fs::write(directory.join("config.ini"), "target=android-36\n").unwrap();

        let device = AvdStore::new(&avd_root, &user_root)
            .get(&AvdId::new(&device_id).unwrap())
            .unwrap();
        assert_eq!(device.directory, directory);
        assert_eq!(device.target.as_deref(), Some("android-36"));

        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn applies_hardware_and_boot_mode_to_ini_document() {
        let mut doc = IniDocument::parse("AvdId=phone\nhw.ramSize=2048\n");
        apply_hardware(
            &mut doc,
            &HardwareConfig {
                ram_mib: Some(4096),
                cpu_count: Some(6),
                screen_width: Some(1600),
                screen_height: Some(900),
                screen_density: Some(280),
                orientation: Some(model::ScreenOrientation::Landscape),
                storage_mib: Some(8192),
                sdcard_mib: Some(1024),
                vm_heap_mib: Some(512),
                gpu_mode: Some(model::GpuMode::Host),
                device_frame: Some(false),
            },
        );
        apply_default_boot(&mut doc, DefaultBootMode::Cold);
        assert_eq!(doc.get("hw.ramSize"), Some("4096"));
        assert_eq!(doc.get("hw.cpu.ncore"), Some("6"));
        assert_eq!(doc.get("hw.lcd.width"), Some("1600"));
        assert_eq!(doc.get("hw.lcd.height"), Some("900"));
        assert_eq!(doc.get("hw.lcd.density"), Some("280"));
        assert_eq!(doc.get("hw.initialOrientation"), Some("landscape"));
        assert_eq!(doc.get("disk.dataPartition.size"), Some("8192M"));
        assert_eq!(doc.get("hw.sdCard"), Some("yes"));
        assert_eq!(doc.get("sdcard.size"), Some("1024M"));
        assert_eq!(doc.get("vm.heapSize"), Some("512"));
        assert_eq!(doc.get("hw.gpu.enabled"), Some("yes"));
        assert_eq!(doc.get("hw.gpu.mode"), Some("host"));
        assert_eq!(doc.get("showDeviceFrame"), Some("no"));
        assert_eq!(doc.get("fastboot.forceColdBoot"), Some("yes"));
        assert_eq!(doc.get("fastboot.forceFastBoot"), Some("no"));
    }

    #[test]
    fn duplicate_transaction_copies_avd_and_cleans_locks_and_snapshots() {
        let root = temp_root();
        let source_id = AvdId::new(test_id("source")).unwrap();
        let target_id = AvdId::new(test_id("clone")).unwrap();
        let source_dir = root.join(format!("{source_id}.avd"));
        fs::create_dir_all(source_dir.join("snapshots/default_boot")).unwrap();
        fs::create_dir_all(source_dir.join("tmpAdbCmds")).unwrap();
        fs::write(
            root.join(format!("{source_id}.ini")),
            format!(
                "path={}\npath.rel=avd/{source_id}.avd\ntarget=android-36\n",
                source_dir.display()
            ),
        )
        .unwrap();
        fs::write(
            source_dir.join("config.ini"),
            format!("AvdId={source_id}\navd.ini.displayname=Source\n"),
        )
        .unwrap();
        fs::write(source_dir.join("userdata-qemu.img"), "disk-data").unwrap();
        fs::write(source_dir.join("multiinstance.lock"), "123").unwrap();
        fs::write(source_dir.join("hardware-qemu.ini"), "runtime").unwrap();
        fs::write(
            source_dir.join("snapshots/default_boot/snapshot.pb"),
            "snap",
        )
        .unwrap();

        let mut tx =
            DuplicateTransaction::begin(&root, &root, source_id.clone(), target_id.clone())
                .unwrap();
        tx.copy_files().unwrap();
        tx.clean_runtime_state().unwrap();
        tx.rewrite_metadata("Clone Phone").unwrap();

        let target_dir = root.join(format!("{target_id}.avd"));
        assert!(target_dir.join("userdata-qemu.img").is_file());
        assert!(!target_dir.join("multiinstance.lock").exists());
        assert!(!target_dir.join("hardware-qemu.ini").exists());
        assert!(!target_dir.join("snapshots").exists());
        assert!(!target_dir.join("tmpAdbCmds").exists());

        let metadata = AvdStore::new(&root, &root).get(&target_id).unwrap();
        assert_eq!(metadata.display_name.as_deref(), Some("Clone Phone"));

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn move_transaction_rejects_overlapping_target_directory_and_disabling_sdcard_clears_size() {
        let mut doc = IniDocument::parse("hw.sdCard=yes\nsdcard.size=1024M\n");
        apply_hardware(
            &mut doc,
            &HardwareConfig {
                sdcard_mib: Some(0),
                ..HardwareConfig::default()
            },
        );
        assert_eq!(doc.get("hw.sdCard"), Some("no"));
        assert_eq!(doc.get("sdcard.size"), None);

        let root = temp_root();
        let source_id = AvdId::new(test_id("move_overlap")).unwrap();
        let source_dir = root.join(format!("{source_id}.avd"));
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(
            root.join(format!("{source_id}.ini")),
            format!("path={}\ntarget=android-36\n", source_dir.display()),
        )
        .unwrap();
        fs::write(
            source_dir.join("config.ini"),
            format!("AvdId={source_id}\n"),
        )
        .unwrap();

        let nested_target = source_dir.join("nested/moved.avd");
        let err = MoveTransaction::begin(
            &root,
            &root,
            root.join("backup"),
            source_id,
            None,
            Some(nested_target),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn duplicate_preserves_symlinks_rewrites_internal_paths_and_honors_cancellation() {
        let root = temp_root();
        let source_id = AvdId::new(test_id("sym_src")).unwrap();
        let target_id = AvdId::new(test_id("sym_dst")).unwrap();
        let source_dir = root.join(format!("{source_id}.avd"));
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(
            root.join(format!("{source_id}.ini")),
            format!("path={}\ntarget=android-36\n", source_dir.display()),
        )
        .unwrap();
        fs::write(
            source_dir.join("config.ini"),
            format!(
                "AvdId={source_id}\nsdcard.path={}/sdcard.img\n",
                source_dir.display()
            ),
        )
        .unwrap();
        fs::write(source_dir.join("sdcard.img"), "sd").unwrap();
        let has_symlink =
            platform::create_symlink(Path::new("sdcard.img"), &source_dir.join("sdcard.link"))
                .is_ok();

        let mut cancelled_tx =
            DuplicateTransaction::begin(&root, &root, source_id.clone(), target_id.clone())
                .unwrap();
        let cancel_err = cancelled_tx.copy_files_with_cancel(|| true).unwrap_err();
        assert_eq!(cancel_err.code, ErrorCode::Cancelled);

        let mut tx =
            DuplicateTransaction::begin(&root, &root, source_id.clone(), target_id.clone())
                .unwrap();
        tx.copy_files().unwrap();
        tx.clean_runtime_state().unwrap();
        tx.rewrite_metadata("Sym Clone").unwrap();

        let target_dir = root.join(format!("{target_id}.avd"));
        if has_symlink {
            let link_meta = fs::symlink_metadata(target_dir.join("sdcard.link")).unwrap();
            assert!(link_meta.file_type().is_symlink());
            assert_eq!(
                fs::read_link(target_dir.join("sdcard.link")).unwrap(),
                Path::new("sdcard.img")
            );
        }
        let rewritten =
            IniDocument::parse(&fs::read_to_string(target_dir.join("config.ini")).unwrap());
        assert_eq!(
            rewritten.get("sdcard.path"),
            Some(target_dir.join("sdcard.img").to_string_lossy().as_ref())
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn lists_deletes_and_invalidates_snapshots_on_disk() {
        let root = temp_root();
        let id = AvdId::new(test_id("snap_device")).unwrap();
        let dir = root.join(format!("{id}.avd"));
        fs::create_dir_all(dir.join("snapshots/default_boot")).unwrap();
        fs::create_dir_all(dir.join("snapshots/ci_ready/nested")).unwrap();
        fs::create_dir_all(dir.join("snapshots/incomplete")).unwrap();
        fs::write(
            root.join(format!("{id}.ini")),
            format!("path={}\ntarget=android-36\n", dir.display()),
        )
        .unwrap();
        fs::write(dir.join("config.ini"), format!("AvdId={id}\n")).unwrap();
        fs::write(dir.join("snapshots/default_boot/snapshot.pb"), "12345").unwrap();
        fs::write(dir.join("snapshots/ci_ready/snapshot.pb"), "1234").unwrap();
        fs::write(dir.join("snapshots/ci_ready/nested/ram.bin"), "123456").unwrap();
        fs::write(dir.join("snapshots/incomplete/ram.bin"), "partial").unwrap();
        fs::write(dir.join("snapshots/.hidden_file"), "ignore").unwrap();
        fs::write(dir.join("read-snapshot.txt"), "trace").unwrap();
        fs::write(dir.join("snapshot.trace"), "trace").unwrap();

        let store = AvdStore::new(&root, &root);
        let list = store.list_snapshots(&id).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id.as_str(), "ci_ready");
        assert_eq!(list[0].size_bytes.as_value(), Some(&10));
        assert_eq!(list[1].id.as_str(), "default_boot");
        assert_eq!(list[1].size_bytes.as_value(), Some(&5));

        // Incomplete snapshot directory (missing snapshot.pb) is not reported as usable,
        // yet can still be deleted offline to reclaim disk space
        let incomplete = SnapshotId::new("incomplete").unwrap();
        assert!(!store.has_snapshot(&id, &incomplete).unwrap());
        store.delete_snapshot(&id, &incomplete).unwrap();
        assert!(!dir.join("snapshots/incomplete").exists());

        let ci_ready = SnapshotId::new("ci_ready").unwrap();
        assert!(store.has_snapshot(&id, &ci_ready).unwrap());
        store.delete_snapshot(&id, &ci_ready).unwrap();
        assert!(!store.has_snapshot(&id, &ci_ready).unwrap());
        assert_eq!(
            store.delete_snapshot(&id, &ci_ready).unwrap_err().code,
            ErrorCode::PreconditionFailed
        );

        // Editing hardware invalidates default_boot on commit, while compensate preserves it
        let mut rolled_back_edit =
            EditTransaction::begin(&root, &root, root.join("backup-rollback"), id.clone()).unwrap();
        rolled_back_edit
            .set_hardware(&HardwareConfig {
                ram_mib: Some(4096),
                ..HardwareConfig::default()
            })
            .unwrap();
        rolled_back_edit.compensate().unwrap();
        assert!(dir.join("snapshots/default_boot").is_dir());

        let mut committed_edit =
            EditTransaction::begin(&root, &root, root.join("backup-commit"), id.clone()).unwrap();
        committed_edit
            .set_hardware(&HardwareConfig {
                ram_mib: Some(4096),
                ..HardwareConfig::default()
            })
            .unwrap();
        committed_edit.commit().unwrap();
        assert!(store.list_snapshots(&id).unwrap().is_empty());
        assert!(!dir.join("read-snapshot.txt").exists());
        assert!(!dir.join("snapshot.trace").exists());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parses_enriched_device_metadata_and_isolates_corrupted_entries() {
        let root = temp_root();
        fs::create_dir_all(&root).unwrap();

        let healthy_id = AvdId::new(test_id("healthy")).unwrap();
        let healthy_dir = root.join(format!("{healthy_id}.avd"));
        fs::create_dir_all(&healthy_dir).unwrap();
        fs::write(
            root.join(format!("{healthy_id}.ini")),
            format!("path={}\ntarget=android-36\n", healthy_dir.display()),
        )
        .unwrap();
        fs::write(
            healthy_dir.join("config.ini"),
            "avd.ini.displayname=Healthy Phone\n\
             hw.device.name=pixel_9\n\
             image.sysdir.1=system-images/android-36/google_apis/arm64-v8a/\n\
             hw.ramSize=4096\n\
             hw.cpu.ncore=6\n\
             hw.lcd.width=1080\n\
             hw.lcd.height=2424\n\
             hw.lcd.density=420\n\
             hw.initialOrientation=Portrait\n\
             disk.dataPartition.size=6442450944\n\
             sdcard.size=536870912\n\
             vm.heapSize=512M\n\
             hw.gpu.enabled=yes\n\
             hw.gpu.mode=swiftshader_indirect\n\
             showDeviceFrame=true\n\
             fastboot.forceColdBoot=no\n\
             fastboot.forceFastBoot=yes\n\
             fastboot.forceChosenSnapshotBoot=no\n",
        )
        .unwrap();
        fs::write(healthy_dir.join("userdata-qemu.img"), vec![0_u8; 128]).unwrap();

        // 1. Missing path=
        let no_path_id = test_id("corrupt_no_path");
        fs::write(
            root.join(format!("{no_path_id}.ini")),
            "target=android-36\n",
        )
        .unwrap();

        // 2. Missing .avd directory
        let no_dir_id = test_id("corrupt_no_dir");
        let missing_dir = root.join(format!("{no_dir_id}.avd"));
        fs::write(
            root.join(format!("{no_dir_id}.ini")),
            format!("path={}\ntarget=android-36\n", missing_dir.display()),
        )
        .unwrap();

        // 3. .ini is a directory rather than a regular file
        let dir_index_id = test_id("corrupt_dir_index");
        fs::create_dir_all(root.join(format!("{dir_index_id}.ini"))).unwrap();

        // 4. config.ini is a directory rather than a readable file
        let bad_cfg_id = test_id("corrupt_bad_config");
        let bad_cfg_dir = root.join(format!("{bad_cfg_id}.avd"));
        fs::create_dir_all(bad_cfg_dir.join("config.ini")).unwrap();
        fs::write(
            root.join(format!("{bad_cfg_id}.ini")),
            format!("path={}\n", bad_cfg_dir.display()),
        )
        .unwrap();

        let store = AvdStore::new(&root, &root);
        let devices = store.list().unwrap();
        assert_eq!(devices.len(), 1);
        let healthy = &devices[0];
        assert_eq!(healthy.id, healthy_id);
        assert_eq!(healthy.ini_path, root.join(format!("{healthy_id}.ini")));
        assert_eq!(healthy.directory, healthy_dir);
        assert_eq!(healthy.hardware.ram_mib, Some(4096));
        assert_eq!(healthy.hardware.cpu_count, Some(6));
        assert_eq!(healthy.hardware.screen_width, Some(1080));
        assert_eq!(healthy.hardware.screen_height, Some(2424));
        assert_eq!(healthy.hardware.screen_density, Some(420));
        assert_eq!(
            healthy.hardware.orientation,
            Some(ScreenOrientation::Portrait)
        );
        assert_eq!(healthy.hardware.storage_mib, Some(6144));
        assert_eq!(healthy.hardware.sdcard_mib, Some(512));
        assert_eq!(healthy.hardware.vm_heap_mib, Some(512));
        assert_eq!(healthy.hardware.gpu_mode, Some(GpuMode::Software));
        assert_eq!(healthy.hardware.device_frame, Some(true));
        assert_eq!(healthy.default_boot, Some(DefaultBootMode::Quick));
        assert!(healthy.size_bytes.unwrap() > 128);
        assert!(store.get(&healthy_id).unwrap().size_bytes.is_none());
        assert!(
            store
                .get_with_size(&healthy_id)
                .unwrap()
                .size_bytes
                .unwrap()
                > 128
        );

        let corrupted = store.list_corrupted().unwrap();
        assert_eq!(corrupted.len(), 4);
        let by_id = |target: &str| {
            corrupted
                .iter()
                .find(|entry| entry.id.as_str() == target)
                .unwrap()
        };
        assert_eq!(
            by_id(&bad_cfg_id).code,
            CorruptedDeviceCode::UnreadableConfig
        );
        assert_eq!(by_id(&dir_index_id).code, CorruptedDeviceCode::InvalidIndex);
        assert_eq!(
            by_id(&no_dir_id).code,
            CorruptedDeviceCode::MissingDirectory
        );
        assert_eq!(by_id(&no_dir_id).avd_path.as_value(), Some(&missing_dir));
        assert_eq!(by_id(&no_path_id).code, CorruptedDeviceCode::MissingPath);
        assert!(by_id(&no_path_id).avd_path.as_value().is_none());

        // All fastboot flags set to `no` does not falsely report Quick boot
        let all_no = IniDocument::parse(
            "fastboot.forceColdBoot=no\nfastboot.forceFastBoot=no\nfastboot.forceChosenSnapshotBoot=no\n",
        );
        assert_eq!(parse_default_boot(&all_no), None);

        // Re-applying identical parsed hardware preserves existing INI formatting
        let mut mesa_doc = IniDocument::parse(
            "disk.dataPartition.size=6442450944\nhw.gpu.enabled=yes\nhw.gpu.mode=mesa\n",
        );
        let parsed_hw = parse_hardware(&mesa_doc);
        apply_hardware(&mut mesa_doc, &parsed_hw);
        assert_eq!(mesa_doc.get("disk.dataPartition.size"), Some("6442450944"));
        assert_eq!(mesa_doc.get("hw.gpu.mode"), Some("mesa"));

        fs::remove_dir_all(root).unwrap();
    }
}
