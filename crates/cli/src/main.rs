use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::{Args, Parser, Subcommand};
use kit::{
    test_avd_prefix, AvdId, CreateDeviceDraft, DefaultBootMode, DuplicateDeviceDraft,
    EditDeviceDraft, Envelope, Error, ErrorCode, Event, Field, GpuMode, HardwareConfig, Kit,
    KitConfig, MoveDeviceDraft, Operation, Package, PackageFilter, PackageId, PackageKind, Plan,
    ProfileId, ScreenOrientation, StartOptions, SCHEMA_VERSION,
};

#[derive(Debug, Parser)]
#[command(
    name = kit::PRODUCT_NAME,
    version,
    about = "Android virtual device management"
)]
struct Cli {
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    Environment,
    Capabilities,
    Refresh,
    Packages {
        #[command(subcommand)]
        command: PackagesCommand,
    },
    Devices {
        #[command(subcommand)]
        command: DevicesCommand,
    },
    Plan {
        #[command(subcommand)]
        command: PlanCommand,
    },
    Runtime {
        #[command(subcommand)]
        command: RuntimeCommand,
    },
}

#[derive(Debug, Subcommand)]
enum PackagesCommand {
    ListInstalled,
    ListAvailable {
        #[arg(long)]
        api: Option<String>,
        #[arg(long)]
        tag: Option<String>,
        #[arg(long)]
        abi: Option<String>,
        #[arg(long)]
        all_abis: bool,
    },
    Install {
        package: String,
        #[arg(long)]
        approve: bool,
    },
    Remove {
        package: String,
        #[arg(long)]
        approve: bool,
    },
    Update {
        package: Option<String>,
        #[arg(long)]
        approve: bool,
    },
}

#[derive(Debug, Subcommand)]
enum DevicesCommand {
    List,
    Get {
        id: String,
    },
    Profiles,
    Delete {
        id: String,
        #[arg(long)]
        approve: bool,
    },
    CleanupTests {
        #[arg(long)]
        approve: bool,
    },
}

#[derive(Debug, Clone, Default, Args)]
struct HardwareArgs {
    #[arg(long)]
    ram_mib: Option<u32>,
    #[arg(long)]
    cpu_count: Option<u32>,
    #[arg(long)]
    screen_width: Option<u32>,
    #[arg(long)]
    screen_height: Option<u32>,
    #[arg(long)]
    screen_density: Option<u32>,
    #[arg(long)]
    orientation: Option<String>,
    #[arg(long)]
    storage_mib: Option<u32>,
    #[arg(long)]
    sdcard_mib: Option<u32>,
    #[arg(long)]
    vm_heap_mib: Option<u32>,
    #[arg(long)]
    gpu_mode: Option<String>,
    #[arg(long)]
    device_frame: Option<bool>,
}

impl HardwareArgs {
    fn into_config(self) -> Result<HardwareConfig, Error> {
        let orientation = match self.orientation.as_deref() {
            None => None,
            Some("portrait") => Some(ScreenOrientation::Portrait),
            Some("landscape") => Some(ScreenOrientation::Landscape),
            Some(other) => {
                return Err(Error::new(
                    ErrorCode::InvalidInput,
                    format!("invalid orientation {other}; expected portrait or landscape"),
                ))
            }
        };
        let gpu_mode = match self.gpu_mode.as_deref() {
            None => None,
            Some("auto") => Some(GpuMode::Auto),
            Some("host") => Some(GpuMode::Host),
            Some("software") => Some(GpuMode::Software),
            Some("off") => Some(GpuMode::Off),
            Some(other) => {
                return Err(Error::new(
                    ErrorCode::InvalidInput,
                    format!("invalid gpu_mode {other}; expected auto, host, software, or off"),
                ))
            }
        };
        Ok(HardwareConfig {
            ram_mib: self.ram_mib,
            cpu_count: self.cpu_count,
            screen_width: self.screen_width,
            screen_height: self.screen_height,
            screen_density: self.screen_density,
            orientation,
            storage_mib: self.storage_mib,
            sdcard_mib: self.sdcard_mib,
            vm_heap_mib: self.vm_heap_mib,
            gpu_mode,
            device_frame: self.device_frame,
        })
    }
}

#[derive(Debug, Subcommand)]
enum PlanCommand {
    Create {
        #[arg(long)]
        id: String,
        #[arg(long)]
        profile: String,
        #[arg(long)]
        image: String,
        #[arg(long)]
        display_name: Option<String>,
        #[command(flatten)]
        hardware: HardwareArgs,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    Edit {
        #[arg(long)]
        id: String,
        #[arg(long)]
        display_name: Option<String>,
        #[arg(long)]
        default_boot: Option<String>,
        #[command(flatten)]
        hardware: HardwareArgs,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    Move {
        #[arg(long)]
        id: String,
        #[arg(long)]
        new_id: Option<String>,
        #[arg(long)]
        target_directory: Option<PathBuf>,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    Duplicate {
        #[arg(long)]
        source_id: String,
        #[arg(long)]
        target_id: String,
        #[arg(long)]
        display_name: Option<String>,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    Show {
        path: PathBuf,
    },
    Execute {
        path: PathBuf,
        #[arg(long)]
        approve: bool,
    },
    Recover {
        #[arg(long)]
        approve: bool,
    },
}

#[derive(Debug, Subcommand)]
enum RuntimeCommand {
    Running,
    BootStatus {
        id: String,
    },
    Start {
        id: String,
        #[arg(long)]
        cold: bool,
        #[arg(long)]
        wipe_data: bool,
        #[arg(long)]
        headless: bool,
        #[arg(long)]
        multi_instance: bool,
    },
    Stop {
        id: String,
    },
    StopAll,
}

struct CliFailure {
    error: Error,
    rendered: bool,
}

impl From<Error> for CliFailure {
    fn from(error: Error) -> Self {
        Self {
            error,
            rendered: false,
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            if !failure.rendered {
                if json {
                    eprintln!("{}", render_json(&Envelope::new(&failure.error)));
                } else {
                    eprintln!("{}", failure.error);
                }
            }
            ExitCode::from(exit_code(failure.error.code))
        }
    }
}

async fn run(cli: Cli) -> Result<(), CliFailure> {
    let kit = Kit::new_async(KitConfig::default()).await?;
    match cli.command.unwrap_or(Command::Environment) {
        Command::Environment => {
            let report = kit.environment().await?;
            if cli.json {
                println!("{}", render_json(&Envelope::new(&report)));
            } else {
                println!(
                    "host: {:?} {:?}",
                    report.snapshot.host.platform, report.snapshot.host.architecture
                );
                println!("sdk: {}", report.snapshot.paths.sdk_root.display());
                for tool in report.snapshot.tools {
                    println!(
                        "{}: {:?} {}",
                        tool.name,
                        tool.state,
                        tool.path
                            .map_or_else(|| "missing".into(), |path| path.display().to_string())
                    );
                }
            }
        }
        Command::Capabilities => {
            let capabilities = kit.capabilities().await?;
            if cli.json {
                println!("{}", render_json(&Envelope::new(&capabilities)));
            } else {
                for capability in capabilities {
                    println!("{}: {:?}", capability.id.as_str(), capability.state);
                }
            }
        }
        Command::Refresh => {
            let report = kit.refresh().await?;
            if cli.json {
                println!("{}", render_json(&Envelope::new(&report)));
            } else {
                println!("environment refreshed");
            }
        }
        Command::Packages { command } => match command {
            PackagesCommand::ListInstalled => {
                let packages = kit.list_installed().await?;
                render_packages(&packages, cli.json);
            }
            PackagesCommand::ListAvailable {
                api,
                tag,
                abi,
                all_abis,
            } => {
                let packages = kit
                    .list_available(PackageFilter {
                        kind: None,
                        api,
                        tag,
                        abi,
                        all_abis,
                    })
                    .await?;
                render_packages(&packages, cli.json);
            }
            PackagesCommand::Install { package, approve } => {
                if !approve {
                    return Err(Error::new(
                        ErrorCode::InvalidInput,
                        "package installation requires --approve",
                    )
                    .into());
                }
                let id = PackageId::parse(&package).map_err(Error::from)?;
                run_operation(kit.install(id), cli.json).await?;
            }
            PackagesCommand::Remove { package, approve } => {
                if !approve {
                    return Err(Error::new(
                        ErrorCode::InvalidInput,
                        "package removal requires --approve",
                    )
                    .into());
                }
                let id = PackageId::parse(&package).map_err(Error::from)?;
                run_operation(kit.remove(id), cli.json).await?;
            }
            PackagesCommand::Update { package, approve } => {
                if !approve {
                    return Err(Error::new(
                        ErrorCode::InvalidInput,
                        "package update requires --approve",
                    )
                    .into());
                }
                let id = package
                    .as_deref()
                    .map(PackageId::parse)
                    .transpose()
                    .map_err(Error::from)?;
                run_operation(kit.update(id), cli.json).await?;
            }
        },
        Command::Devices { command } => match command {
            DevicesCommand::List => {
                let devices = kit.list_devices().await?;
                if cli.json {
                    println!("{}", render_json(&Envelope::new(&devices)));
                } else {
                    for device in devices {
                        match device.display_name {
                            Field::Present { value } => println!("{}\t{}", device.id, value),
                            Field::Unavailable | Field::Inapplicable => println!("{}", device.id),
                        }
                    }
                }
            }
            DevicesCommand::Get { id } => {
                let device = kit
                    .get_device(&AvdId::new(id).map_err(Error::from)?)
                    .await?;
                if cli.json {
                    println!("{}", render_json(&Envelope::new(&device)));
                } else {
                    println!("id: {}", device.id);
                    if let Field::Present { value } = device.display_name {
                        println!("name: {value}");
                    }
                    if let Field::Present { value } = device.profile {
                        println!("profile: {value}");
                    }
                    if let Field::Present { value } = device.image {
                        println!("image: {}", value.render_slash());
                    }
                    if let Field::Present { value } = device.target {
                        println!("target: {value}");
                    }
                }
            }
            DevicesCommand::Profiles => {
                let profiles = kit.profiles().await?;
                if cli.json {
                    println!("{}", render_json(&Envelope::new(&profiles)));
                } else {
                    for profile in profiles {
                        println!("{}", profile.id);
                    }
                }
            }
            DevicesCommand::Delete { id, approve } => {
                if !approve {
                    return Err(Error::new(
                        ErrorCode::InvalidInput,
                        "device deletion requires --approve",
                    )
                    .into());
                }
                let id = AvdId::new(id).map_err(Error::from)?;
                run_operation(kit.delete_device(id), cli.json).await?;
            }
            DevicesCommand::CleanupTests { approve } => {
                if !approve {
                    return Err(Error::new(
                        ErrorCode::InvalidInput,
                        "test AVD cleanup requires --approve",
                    )
                    .into());
                }
                let prefix = test_avd_prefix();
                let ids = kit
                    .list_devices()
                    .await?
                    .into_iter()
                    .map(|device| device.id)
                    .filter(|id| id.as_str().starts_with(&prefix))
                    .collect::<Vec<_>>();
                for id in ids {
                    run_operation(kit.stop(id.clone()), cli.json).await?;
                    run_operation(kit.delete_device(id), cli.json).await?;
                }
            }
        },
        Command::Plan { command } => match command {
            PlanCommand::Create {
                id,
                profile,
                image,
                display_name,
                hardware,
                output,
            } => {
                let plan = kit.plan_create(CreateDeviceDraft {
                    id: AvdId::new(id).map_err(Error::from)?,
                    profile: ProfileId::new(profile).map_err(Error::from)?,
                    image: parse_image(&image)?,
                    display_name,
                    hardware: hardware.into_config()?,
                })?;
                if let Some(path) = output {
                    write_plan(&path, &plan)?;
                }
                render_plan(&plan, cli.json);
            }
            PlanCommand::Edit {
                id,
                display_name,
                default_boot,
                hardware,
                output,
            } => {
                let default_boot = match default_boot.as_deref() {
                    None => None,
                    Some("quick") => Some(DefaultBootMode::Quick),
                    Some("cold") => Some(DefaultBootMode::Cold),
                    Some(other) => {
                        return Err(Error::new(
                            ErrorCode::InvalidInput,
                            format!("invalid default_boot {other}; expected quick or cold"),
                        )
                        .into())
                    }
                };
                let plan = kit.plan_edit(EditDeviceDraft {
                    id: AvdId::new(id).map_err(Error::from)?,
                    display_name,
                    hardware: hardware.into_config()?,
                    default_boot,
                })?;
                if let Some(path) = output {
                    write_plan(&path, &plan)?;
                }
                render_plan(&plan, cli.json);
            }
            PlanCommand::Move {
                id,
                new_id,
                target_directory,
                output,
            } => {
                let plan = kit.plan_move(MoveDeviceDraft {
                    id: AvdId::new(id).map_err(Error::from)?,
                    new_id: new_id.map(AvdId::new).transpose().map_err(Error::from)?,
                    target_directory,
                })?;
                if let Some(path) = output {
                    write_plan(&path, &plan)?;
                }
                render_plan(&plan, cli.json);
            }
            PlanCommand::Duplicate {
                source_id,
                target_id,
                display_name,
                output,
            } => {
                let plan = kit.plan_duplicate(DuplicateDeviceDraft {
                    source_id: AvdId::new(source_id).map_err(Error::from)?,
                    target_id: AvdId::new(target_id).map_err(Error::from)?,
                    display_name,
                })?;
                if let Some(path) = output {
                    write_plan(&path, &plan)?;
                }
                render_plan(&plan, cli.json);
            }
            PlanCommand::Show { path } => {
                let plan = read_plan(&path)?;
                render_plan(&plan, cli.json);
            }
            PlanCommand::Execute { path, approve } => {
                if !approve {
                    return Err(Error::new(
                        ErrorCode::InvalidInput,
                        "plan execution requires --approve",
                    )
                    .into());
                }
                let plan = read_plan(&path)?;
                run_operation(kit.execute_plan(plan), cli.json).await?;
            }
            PlanCommand::Recover { approve } => {
                if !approve {
                    return Err(Error::new(
                        ErrorCode::InvalidInput,
                        "incomplete plan recovery requires --approve",
                    )
                    .into());
                }
                run_operation(kit.recover_incomplete_plans(), cli.json).await?;
            }
        },
        Command::Runtime { command } => match command {
            RuntimeCommand::Running => {
                let instances = kit.running().await?;
                if cli.json {
                    println!("{}", render_json(&Envelope::new(&instances)));
                } else {
                    for instance in instances {
                        println!(
                            "{}\t{}",
                            instance.id,
                            instance
                                .serial
                                .as_value()
                                .map_or("unavailable", |serial| serial.as_str())
                        );
                    }
                }
            }
            RuntimeCommand::BootStatus { id } => {
                let status = kit
                    .boot_status(&AvdId::new(id).map_err(Error::from)?)
                    .await?;
                if cli.json {
                    println!("{}", render_json(&Envelope::new(status)));
                } else {
                    println!("{status:?}");
                }
            }
            RuntimeCommand::Start {
                id,
                cold,
                wipe_data,
                headless,
                multi_instance,
            } => {
                let id = AvdId::new(id).map_err(Error::from)?;
                let options = StartOptions {
                    cold,
                    wipe_data,
                    headless,
                    multi_instance,
                };
                run_operation(kit.start(id, options), cli.json).await?;
            }
            RuntimeCommand::Stop { id } => {
                let id = AvdId::new(id).map_err(Error::from)?;
                run_operation(kit.stop(id), cli.json).await?;
            }
            RuntimeCommand::StopAll => {
                run_operation(kit.stop_all(), cli.json).await?;
            }
        },
    }
    Ok(())
}

async fn run_operation(operation: Operation, json: bool) -> Result<(), CliFailure> {
    let cancellation = tokio::signal::ctrl_c();
    tokio::pin!(cancellation);
    let mut cancellation_requested = false;
    loop {
        let event = if cancellation_requested {
            operation.next_event().await
        } else {
            tokio::select! {
                event = operation.next_event() => event,
                signal = &mut cancellation => {
                    operation.cancel();
                    cancellation_requested = true;
                    if let Err(error) = signal {
                        return Err(Error::new(
                            ErrorCode::Internal,
                            format!("install Ctrl-C handler: {error}"),
                        ).into());
                    }
                    continue;
                }
            }
        };
        let Some(event) = event else {
            break;
        };
        if json {
            println!("{}", render_json_line(&Envelope::new(event)));
        } else {
            render_event(&event);
        }
    }
    match operation.result().await {
        Ok(result) => {
            if json {
                println!("{}", render_json_line(&Envelope::new(result)));
            } else {
                println!("{result:?}");
            }
            Ok(())
        }
        Err(error) if json => {
            println!("{}", render_json_line(&Envelope::new(&error)));
            Err(CliFailure {
                error,
                rendered: true,
            })
        }
        Err(error) => Err(error.into()),
    }
}

fn render_event(event: &Event) {
    match event {
        Event::StepStarted { message, .. }
        | Event::StepFinished { message, .. }
        | Event::CompensationStarted { message, .. }
        | Event::CompensationFinished { message, .. }
        | Event::Warning { message } => println!("{message}"),
        Event::Progress { ratio } => match ratio {
            Some(ratio) => println!("{:.0}%", ratio * 100.0),
            None => println!("progress unavailable"),
        },
        Event::Log { line, .. } => println!("{line}"),
        _ => println!("{}", render_json_line(event)),
    }
}

fn parse_image(value: &str) -> Result<PackageId, Error> {
    match PackageId::parse(value) {
        Ok(id) if id.kind == PackageKind::SystemImage => Ok(id),
        _ => Err(Error::new(
            ErrorCode::InvalidInput,
            "image must be system-images;android-<api>;<tag>;<abi>",
        )),
    }
}

fn read_plan(path: &Path) -> Result<Plan, Error> {
    let contents = fs::read_to_string(path).map_err(|error| {
        Error::new(
            ErrorCode::InvalidInput,
            format!("read plan {}: {error}", path.display()),
        )
    })?;
    let envelope: Envelope<Plan> = serde_json::from_str(&contents).map_err(|error| {
        Error::new(
            ErrorCode::InvalidInput,
            format!("parse plan {}: {error}", path.display()),
        )
    })?;
    if envelope.schema_version != SCHEMA_VERSION {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            format!(
                "plan {} uses schema {}, but this build reads schema {SCHEMA_VERSION}",
                path.display(),
                envelope.schema_version
            ),
        ));
    }
    Ok(envelope.data)
}

fn write_plan(path: &Path, plan: &Plan) -> Result<(), Error> {
    let contents = format!("{}\n", render_json(&Envelope::new(plan)));
    fs::write(path, contents).map_err(|error| {
        Error::new(
            ErrorCode::Internal,
            format!("write plan {}: {error}", path.display()),
        )
    })
}

fn render_plan(plan: &Plan, json: bool) {
    if json {
        println!("{}", render_json(&Envelope::new(plan)));
    } else {
        println!("plan: {} ({:?})", plan.id, plan.kind);
        for step in &plan.steps {
            println!("  {}: {}", step.id, step.description);
        }
    }
}

fn render_packages(packages: &[Package], json: bool) {
    if json {
        println!("{}", render_json(&Envelope::new(packages)));
    } else {
        for package in packages {
            match &package.revision {
                Field::Present { value } => {
                    println!("{}\t{value}", package.id.render_slash());
                }
                Field::Unavailable | Field::Inapplicable => {
                    println!("{}", package.id.render_slash());
                }
            }
        }
    }
}

fn exit_code(code: ErrorCode) -> u8 {
    match code {
        ErrorCode::InvalidInput => 2,
        ErrorCode::CapabilityUnavailable
        | ErrorCode::ToolNotFound
        | ErrorCode::PlatformNotSupported => 3,
        ErrorCode::PreconditionFailed
        | ErrorCode::DeviceRunning
        | ErrorCode::DeviceNotFound
        | ErrorCode::NameConflict
        | ErrorCode::PackageNotFound => 4,
        ErrorCode::Cancelled | ErrorCode::Timeout => 5,
        _ => 1,
    }
}

fn render_json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string_pretty(value).expect("public response models must serialize")
}

fn render_json_line<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("public response models must serialize")
}

#[cfg(test)]
mod tests {
    use super::*;
    use kit::Reason;

    #[test]
    fn cli_error_json_matches_golden_contract() {
        let error = Error::capability_unavailable(
            "runtime_start is unavailable",
            vec![Reason::not_implemented()],
        );
        let actual = format!("{}\n", render_json(&Envelope::new(error)));
        assert_eq!(actual, include_str!("../tests/golden/error-response.json"));
    }

    #[test]
    fn stable_exit_codes_cover_every_error_class() {
        assert_eq!(exit_code(ErrorCode::Internal), 1);
        assert_eq!(exit_code(ErrorCode::InvalidInput), 2);
        assert_eq!(exit_code(ErrorCode::CapabilityUnavailable), 3);
        assert_eq!(exit_code(ErrorCode::NameConflict), 4);
        assert_eq!(exit_code(ErrorCode::Cancelled), 5);
    }

    #[test]
    fn parses_both_repository_and_path_image_ids() {
        let semicolon = parse_image("system-images;android-36;google_apis;arm64-v8a").unwrap();
        let slash = parse_image("system-images/android-36/google_apis/arm64-v8a").unwrap();
        assert_eq!(semicolon, slash);
    }
}
