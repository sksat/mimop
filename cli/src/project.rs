//! Resolve projects once, before run and check validate the effective options.
use crate::run::{BootArg, MmioPolicyArg, RunArgs};
use clap::ValueEnum;
use std::path::{Path, PathBuf};

pub(crate) fn inside(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let resolved = path
        .canonicalize()
        .map_err(|e| format!("expected file {}: {e}", path.display()))?;
    if !resolved.starts_with(root) {
        return Err(format!("{} resolves outside the project", path.display()));
    }
    if !resolved.is_file() {
        return Err(format!("expected a file at {}", path.display()));
    }
    Ok(resolved)
}

pub(crate) fn resolve(args: &mut RunArgs) -> Result<(), String> {
    if args.load_state.is_some() {
        if Path::new("mimop.toml").exists() {
            return Err("--load-state cannot be combined with the project in ./mimop.toml".into());
        }
        return Ok(());
    }
    let input = args.firmware.as_deref().unwrap_or(Path::new("."));
    let dir = if input.is_dir() {
        input
    } else if input.file_name().is_some_and(|n| n == "mimop.toml") {
        input
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    } else {
        return Ok(());
    };
    let root = dir.canonicalize().map_err(|e| {
        format!(
            "expected a project directory containing mimop.toml at {}: {e}",
            dir.display()
        )
    })?;
    let manifest = inside(&root, &root.join("mimop.toml"))?;
    let text =
        std::fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let project = mimop::project::parse(&text, |_asset, name| {
        #[cfg(feature = "scenario")]
        if _asset == mimop::project::Asset::Scenario
            && let Some(path) = &args.scenario
        {
            return Ok(path.clone());
        }
        inside(&root, &root.join(name))
    })
    .map_err(|e| format!("{}: {e}", root.display()))?;
    if project.is_network() {
        if args.board.is_some() {
            return Err("--board is not for projects with several boards or [[wires]]".into());
        }
        let boards = project
            .boards
            .iter()
            .map(|member| {
                let mut one = args.clone();
                board_args(&mut one, &root, member)?;
                Ok((member.config.id.clone(), one))
            })
            .collect::<Result<_, String>>()?;
        if project.scenario.is_some() {
            return Err(
                "mimop.toml: a scenario needs a project with one board and no [[wires]]".into(),
            );
        }
        args.network = Some(crate::network_cmd::Network {
            boards,
            wires: project.wires,
            ethernet: project.ethernet,
            timeout: args.timeout,
            verbose: args.verbose,
        });
        return Ok(());
    }
    let member = project.single_board().map_err(|e| e.to_string())?;
    args.project_view = Some((project.name.clone(), project.arrangement(member)));
    board_args(args, &root, member)?;
    #[cfg(feature = "scenario")]
    if let Some((file, seed)) = project.scenario {
        args.scenario = Some(file);
        args.seed = args.seed.or(seed);
    }
    #[cfg(not(feature = "scenario"))]
    if project.scenario.is_some() {
        return Err("mimop.toml: scenario requires the scenario feature".into());
    }
    Ok(())
}

/// Fill in what the manifest says about one board. Options of the command line win.
fn board_args(
    args: &mut RunArgs,
    root: &Path,
    member: &mimop::project::ProjectBoard<PathBuf>,
) -> Result<(), String> {
    let config = &member.config;
    let board = if config.kind.ends_with(".toml") {
        let file = inside(root, &root.join(&config.kind))?;
        crate::cli::definition::install(&file).map(crate::run::Board::Custom)
    } else {
        crate::run::parse_board(&config.kind)
    }
    .map_err(|e| format!("mimop.toml boards.type: {e}"))?;
    if args.board.is_some_and(|b| b != board) {
        return Err(format!(
            "--board conflicts with mimop.toml boards.type '{}'",
            config.kind
        ));
    }
    args.board = Some(board);
    if args.usb_peer.is_none()
        && let Some(spec) = &config.usb_peer
    {
        args.usb_peer = Some(project_peer(root, spec)?);
    }
    args.firmware = Some(member.firmware.clone());
    args.load_addr = args.load_addr.or(config.load_addr);
    args.xip_cache_exact |= config.xip_cache_exact;
    args.xip_strict |= config.xip_strict;
    args.fixed_sys_clock |= config.fixed_sys_clock;
    args.gpin0_hz = args.gpin0_hz.or(config.gpin0_hz);
    args.gpin1_hz = args.gpin1_hz.or(config.gpin1_hz);
    args.timer2_clock = args
        .timer2_clock
        .take()
        .or_else(|| config.timer2_clock.clone());
    args.variant.package = args
        .variant
        .package
        .take()
        .or_else(|| config.package.clone());
    args.variant.revision = args
        .variant
        .revision
        .take()
        .or_else(|| config.revision.clone());
    if args.variant.overrides.is_empty() {
        for item in &config.errata {
            args.variant.overrides.push(
                item.parse()
                    .map_err(|e| format!("mimop.toml boards.errata: {e}"))?,
            );
        }
    }
    if args.mmio.is_none()
        && let Some(mmio) = &config.mmio
    {
        args.mmio = Some(
            MmioPolicyArg::from_str(mmio, false)
                .map_err(|e| format!("mimop.toml boards.mmio: {e}"))?,
        );
    }
    if args.boot.is_none()
        && let Some(boot) = &config.boot
    {
        args.boot = Some(
            BootArg::from_str(boot, false).map_err(|e| format!("mimop.toml boards.boot: {e}"))?,
        );
    }
    let (ids, mut components): (Vec<_>, Vec<_>) = member.components.iter().cloned().unzip();
    args.project_ids = ids;
    components.append(&mut args.component);
    args.component = components;
    Ok(())
}

impl RunArgs {
    pub fn component_error(&self, error: String) -> String {
        if self.project_ids.is_empty() {
            return error;
        }
        let mapping = self
            .project_ids
            .iter()
            .zip(&self.component)
            .map(|(id, spec)| format!("{id}: {spec}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{error} (mimop.toml components: {mapping})")
    }
}

pub(crate) fn project_peer(root: &Path, spec: &str) -> Result<String, String> {
    if let Some(name) = spec.strip_prefix("board:") {
        let path = inside(root, &root.join(name))?;
        return Ok(format!(
            "board:{}",
            path.to_str().ok_or("non-UTF8 USB firmware path")?
        ));
    }
    Ok(spec.into())
}
pub(crate) fn peer_input(spec: &str) -> Result<mimop::record::input::UsbInput, String> {
    let (spec, bytes) = if let Some(name) = spec.strip_prefix("board:") {
        let file = std::fs::File::open(name).map_err(|e| format!("{name}: {e}"))?;
        use std::io::Read;
        let mut bytes = vec![];
        file.take(4194305)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        ("board", bytes)
    } else {
        (spec, vec![])
    };
    Ok(mimop::record::input::UsbInput::Peer {
        spec: spec.into(),
        bytes,
    })
}
