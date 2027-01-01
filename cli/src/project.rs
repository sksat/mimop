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
    args.project_view = Some((project.name.clone(), project.arrangement()));
    let config = project.board;
    let board = crate::run::parse_board(&config.kind)
        .map_err(|e| format!("mimop.toml boards.type: {e}"))?;
    if args.board.is_some_and(|b| b != board) {
        return Err(format!(
            "--board conflicts with mimop.toml boards.type '{}'",
            config.kind
        ));
    }
    args.board = Some(board);
    args.firmware = Some(project.firmware);
    args.load_addr = args.load_addr.or(config.load_addr);
    args.timer2_clock = args.timer2_clock.take().or(config.timer2_clock);
    if args.variant.package.is_none()
        && let Some(package) = config.package
    {
        args.variant.package = Some(
            package
                .parse()
                .map_err(|e| format!("mimop.toml boards.package: {e}"))?,
        );
    }
    if args.variant.revision.is_none()
        && let Some(rev) = config.revision
    {
        args.variant.revision = Some(
            rev.parse()
                .map_err(|e| format!("mimop.toml boards.revision: {e}"))?,
        );
    }
    if args.variant.overrides.is_empty() {
        for item in config.errata {
            args.variant.overrides.push(
                item.parse()
                    .map_err(|e| format!("mimop.toml boards.errata: {e}"))?,
            );
        }
    }
    if args.mmio.is_none()
        && let Some(mmio) = config.mmio
    {
        args.mmio = Some(
            MmioPolicyArg::from_str(&mmio, false)
                .map_err(|e| format!("mimop.toml boards.mmio: {e}"))?,
        );
    }
    if args.boot.is_none()
        && let Some(boot) = config.boot
    {
        args.boot = Some(
            BootArg::from_str(&boot, false).map_err(|e| format!("mimop.toml boards.boot: {e}"))?,
        );
    }
    if args.boot == Some(BootArg::RomFlash) && args.bootrom.is_none() {
        return Err("rom-flash projects require --bootrom <file>".into());
    }
    let (ids, mut components): (Vec<_>, Vec<_>) = project.components.into_iter().unzip();
    args.project_ids = ids;
    components.append(&mut args.component);
    args.component = components;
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
