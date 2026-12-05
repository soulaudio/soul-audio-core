//! Repo automation. Run via the cargo alias: `cargo xtask <command>`.
//!
//! Pure Rust (no external task runner) so it behaves identically on Windows,
//! macOS, Linux, and CI. Git hooks are managed by lefthook (`lefthook.yml`);
//! the pre-push hook runs `cargo xtask verify`.

use std::path::Path;
use std::process::{Command, exit};

mod bench_check;
mod commit_msg;
mod convolve_tables;
mod filterbank_tables;
mod gate;
mod opus_tables;
mod ps_tables;
mod resample_tables;
mod sbr_tables;
mod silk_tables;
mod vorbis_tables;

const USAGE: &str = "usage: cargo xtask <verify|ci|precommit|qa-audio|real-lib-check|bench-check|check-commit-msg <file>|gen-resample-tables|gen-convolve-tables|gen-filterbank-tables|gen-sbr-tables|gen-ps-tables|gen-vorbis-tables|gen-opus-tables|gen-silk-tables>";

fn main() {
    let cmd = std::env::args().nth(1).unwrap_or_default();
    let result = match cmd.as_str() {
        // `verify` = the change-scoped gate (pre-push hook, dev PRs); `ci` = the
        // full authoritative gate (CI on dev->main and main).
        "verify" => gate::verify_scoped(&std::env::args().skip(2).collect::<Vec<_>>()),
        "ci" => verify(),
        "precommit" => gate::precommit(),
        "qa-audio" => qa_audio(),
        // Read-only scan + bake of a real library (SOUL_REAL_LIB); never part of `ci`.
        "real-lib-check" => run(&[
            "test",
            "-p",
            "soul-audio-import",
            "--test",
            "real_library",
            "--",
            "--ignored",
            "--nocapture",
        ]),
        // Release benches vs the v9 budgets (spec §5); its own CI job, never part of `ci`.
        "bench-check" => bench_check::run(),
        "check-commit-msg" => commit_msg::check(std::env::args().nth(2)),
        "gen-resample-tables" => resample_tables::run(),
        "check-resample-tables" => resample_tables::check(),
        "gen-convolve-tables" => convolve_tables::run(),
        "check-convolve-tables" => convolve_tables::check(),
        "gen-filterbank-tables" => filterbank_tables::run(),
        "check-filterbank-tables" => filterbank_tables::check(),
        "gen-sbr-tables" => sbr_tables::run(),
        "check-sbr-tables" => sbr_tables::check(),
        "gen-ps-tables" => ps_tables::run(),
        "check-ps-tables" => ps_tables::check(),
        "gen-vorbis-tables" => vorbis_tables::run(),
        "check-vorbis-tables" => vorbis_tables::check(),
        "gen-opus-tables" => opus_tables::run(),
        "check-opus-tables" => opus_tables::check(),
        "gen-silk-tables" => silk_tables::run(),
        "check-silk-tables" => silk_tables::check(),
        "" => {
            eprintln!("{USAGE}");
            exit(2);
        }
        other => {
            eprintln!("unknown xtask command: {other:?}");
            eprintln!("{USAGE}");
            exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("xtask failed: {e}");
        exit(1);
    }
}

/// Run a cargo subcommand, returning an error string on non-zero exit.
fn run(args: &[&str]) -> Result<(), String> {
    run_env(&[], args)
}

/// [`run`] with extra environment variables set for the child cargo.
///
/// `env` **replaces** any ambient value of the same variable, by design: the
/// rustdoc gate passes `RUSTDOCFLAGS=-D warnings` so a developer's own
/// `RUSTDOCFLAGS` can neither weaken nor change the gate.
fn run_env(env: &[(&str, &str)], args: &[&str]) -> Result<(), String> {
    let shown: String = env.iter().map(|(k, v)| format!("{k}={v:?} ")).collect();
    println!("+ {shown}cargo {}", args.join(" "));
    let status = Command::new(env!("CARGO"))
        .envs(env.iter().copied())
        .args(args)
        .status()
        .map_err(|e| format!("spawning cargo: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "`{shown}cargo {}` failed ({status})",
            args.join(" ")
        ))
    }
}

/// Full gate: format, lint, host tests, the no_std core build, and the firmware
/// build for the STM32 target. This is what CI and the pre-push hook run.
fn verify() -> Result<(), String> {
    run(&["fmt", "--all", "--", "--check"])?;
    run(&["clippy", "--all-targets", "--", "-D", "warnings"])?;
    // `--all-targets` above runs with DEFAULT features only, so the
    // `build`-gated encoder/writer/baker code (soul-audio-index,
    // soul-audio-artbake) is never clippy-checked by it. Lint those
    // explicitly under their `build` feature too.
    run(&[
        "clippy",
        "-p",
        "soul-audio-index",
        "--all-targets",
        "--features",
        "build",
        "--",
        "-D",
        "warnings",
    ])?;
    run(&[
        "clippy",
        "-p",
        "soul-audio-artbake",
        "--all-targets",
        "--features",
        "build",
        "--",
        "-D",
        "warnings",
    ])?;
    // Rustdoc gate for every crate the v9 data layer touches: a broken or
    // private intra-doc link (a renamed/removed item a doc still names, a public
    // doc pointing at a private item) is an error. Scoped to these crates
    // (cheap: no codegen) rather than the whole workspace. `soul-audio-index`
    // under `build` covers both the no_std reader and the std baker; the
    // `soul-audio-tags` kernel doc is checked under `std` so its `alloc`/`std`
    // items resolve.
    for args in [
        &[
            "doc",
            "--no-deps",
            "-p",
            "soul-audio-index",
            "--features",
            "build",
        ][..],
        &["doc", "--no-deps", "-p", "soul-audio-import"][..],
        &["doc", "--no-deps", "-p", "soul-audio-organize"][..],
        &["doc", "--no-deps", "-p", "soul-audio-catalog"][..],
        &["doc", "--no-deps", "-p", "soul-audio-multicatalog"][..],
        &["doc", "--no-deps", "-p", "soul-audio-lyrics"][..],
        &[
            "doc",
            "--no-deps",
            "-p",
            "soul-audio-tags",
            "--features",
            "std",
        ][..],
    ] {
        run_env(&[("RUSTDOCFLAGS", "-D warnings")], args)?;
    }
    // The checked-in generated tables must match their generators.
    resample_tables::check()?;
    convolve_tables::check()?;
    filterbank_tables::check()?;
    sbr_tables::check()?;
    ps_tables::check()?;
    vorbis_tables::check()?;
    opus_tables::check()?;
    silk_tables::check()?;
    run(&["test"])?;
    // The Vorbis embedded profile (design spec "Profiles" / Task 11) is a
    // separate const configuration (stereo + 4096 max block) from the default
    // desktop build `test` just exercised — run its host tests too, so the
    // profile-cap rejection path (`new_rejects_blocksize_over_the_profile_cap`)
    // and every other Vorbis test actually execute under it, not just compile.
    run(&[
        "test",
        "-p",
        "soul-audio-core",
        "--features",
        "vorbis-embedded-profile",
    ])?;
    // The embedded `AnyDecoder` profile (drops the surround-Opus variant for a
    // stereo DAP's SRAM budget) is likewise a separate const/enum configuration
    // from the default desktop build — run its host tests too, so the
    // surround-Opus-is-now-`Unsupported` path and the `size_of::<AnyDecoder<S>>()`
    // budget guard actually execute under it.
    run(&[
        "test",
        "-p",
        "soul-audio-core",
        "--features",
        "embedded-profile",
    ])?;
    // The `.soulidx` baker, the Floyd-Steinberg art encoder, and the
    // art_id/art.blob round-trip live behind the `build` feature (std) and are
    // `required-features`-gated, so the default `cargo test` above SKIPS them.
    // Run those host tests explicitly so the desktop bake path is actually gated.
    run(&["test", "-p", "soul-audio-index", "--features", "build"])?;
    run(&["test", "-p", "soul-audio-artbake", "--features", "build"])?;
    // soul-audio-tags' real-file tests are `std`-gated the same way (the
    // `differential` parity check vs lofty and the `replaygain` RVA2 acceptance
    // test both need `read_owned` + `std::fs`, and their test targets are
    // `required-features = ["std"]`). Without this line the default `cargo test`
    // above compiles neither, so the lofty parity gate and the real-MP3
    // ReplayGain gate were never actually run by anything.
    run(&["test", "-p", "soul-audio-tags", "--features", "std"])?;
    // The STM32 discipline gates: the core, engine, and queue must build no_std
    // for the target, and the firmware must link for it.
    run(&[
        "build",
        "-p",
        "soul-audio-core",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
    ])?;
    // The .soulidx art.blob reader (DAP ArtStore) must also cross-build no_std —
    // its heavy `image`-based encoder/writer stays behind the `build` feature,
    // off by default, so this proves the no_std surface never pulls it in.
    run(&[
        "build",
        "-p",
        "soul-audio-artbake",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
    ])?;
    // The arena-generic Vorbis codec must also cross-build under the embedded
    // profile (smaller channel/blocksize caps) — the const configuration a
    // future firmware build (issue #32) will actually use once it wires an
    // arena.
    run(&[
        "build",
        "-p",
        "soul-audio-core",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
        "--features",
        "vorbis-embedded-profile",
    ])?;
    // The embedded `AnyDecoder` profile must also cross-build no_std — the
    // const configuration a stereo-SRAM-budget firmware build actually wants
    // (drops the surround-Opus variant; implies `vorbis-embedded-profile`).
    run(&[
        "build",
        "-p",
        "soul-audio-core",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
        "--features",
        "embedded-profile",
    ])?;
    run(&[
        "build",
        "-p",
        "soul-audio-engine",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
    ])?;
    run(&[
        "build",
        "-p",
        "soul-audio-queue",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
    ])?;
    run(&[
        "build",
        "-p",
        "soul-audio-control",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
    ])?;
    // The DSP-chain + audio-profile model the DAP reads. `--no-default-features`
    // excludes the optional serde exchange format, so this gates the pure no_std
    // model surface; its build also cross-compiles `soul-audio-eq` transitively.
    run(&[
        "build",
        "-p",
        "soul-audio-dsp",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
    ])?;
    // And the full no_std surface including the serde exchange format (serde with
    // `alloc`, no std) — the shape the DAP deserializes a baked profile from.
    run(&[
        "build",
        "-p",
        "soul-audio-dsp",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
        "--features",
        "serde",
    ])?;
    // The playlist model (durable locators + editable playlist + cover
    // selection) the DAP reuses for its own playlist UI. Same split as
    // `soul-audio-dsp` above: the pure no_std model, then with the optional
    // serde (de)serialization surface.
    run(&[
        "build",
        "-p",
        "soul-audio-playlist",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
    ])?;
    run(&[
        "build",
        "-p",
        "soul-audio-playlist",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
        "--features",
        "serde",
    ])?;
    // The play-history + statistics model the DAP reuses for its own history
    // UI. Same split as `soul-audio-playlist` above: the pure no_std model,
    // then with the optional serde export surface.
    run(&[
        "build",
        "-p",
        "soul-audio-history",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
    ])?;
    run(&[
        "build",
        "-p",
        "soul-audio-history",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
        "--features",
        "serde",
    ])?;
    run(&[
        "build",
        "-p",
        "soul-audio-tags",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
    ])?;
    // The loudness analyzer (ReplayGain scan) is no_std/no-alloc/libm-free and
    // must cross-build for the DAP like the rest of the kernel tier.
    run(&[
        "build",
        "-p",
        "soul-audio-loudness",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
    ])?;
    run(&[
        "build",
        "-p",
        "soul-audio-firmware",
        "--target",
        "thumbv7em-none-eabihf",
    ])?;
    println!("verify: OK");
    Ok(())
}

/// Manual **by-ear QA**: play every `testdata/` fixture on the default output
/// device, then a gapless queue. The rendered signal is asserted automatically
/// by the test suite; this is for the one thing tests can't check — that it
/// actually *sounds* right through the real device. Never part of `verify`.
fn qa_audio() -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("no workspace root")?;
    let fixture = |name: &str| {
        root.join("testdata")
            .join(name)
            .to_string_lossy()
            .into_owned()
    };

    println!("── QA by ear ──────────────────────────────────────────────");
    println!("The same 2 s signal is in every format:");
    println!("  A4 (440 Hz) on the LEFT, E5 (659 Hz) on the RIGHT, -6 dB, 50 ms fades.");
    println!("Listen for: identical across formats, clean (no buzz/aliasing),");
    println!("correct channels (A left / E right), and no clicks at the edges.");
    println!("Playing at 44.1 kHz through your (likely 48 kHz) device also tests the resampler.\n");

    // Build the playback binary once so its build output doesn't interleave.
    run(&[
        "build",
        "-q",
        "-p",
        "soul-audio-cli",
        "--features",
        "playback",
    ])?;

    for (label, name, hint) in [
        ("WAV", "tone.wav", "the reference"),
        ("FLAC", "tone.flac", "should sound identical to the WAV"),
        ("MP3", "tone.mp3", "lossy — a hair different is expected"),
        ("Ogg-FLAC", "tone.ogg", "should sound identical to the WAV"),
        (
            "ALAC (.m4a)",
            "tone.m4a",
            "Apple Lossless — should sound identical to the WAV",
        ),
        (
            "AAC-LC (.m4a)",
            "tone-aac.m4a",
            "AAC-LC — should sound like the WAV",
        ),
        ("AAC (ADTS)", "tone.aac", "raw AAC stream"),
        (
            "Vorbis (.ogg)",
            "tone-vorbis.ogg",
            "libvorbis — should sound like the WAV (Vorbis is dispatched by soul-audio-desktop, not AnyDecoder)",
        ),
        (
            "Opus (.opus)",
            "tone.opus",
            "libopus (CELT) — should sound like the WAV (RFC 7845 pre-skip/end-trim applied)",
        ),
        (
            "DSD (DSF)",
            "tone.dsf",
            "1-bit DSD64 decimated to PCM — same chord, faint hiss OK",
        ),
    ] {
        println!("\n=== {label} ({name}) — {hint} ===");
        play_fixtures(&[fixture(name)])?;
    }

    println!("\n=== gapless: WAV → FLAC — should be ONE continuous chord, no gap or click ===");
    play_fixtures(&[fixture("tone.wav"), fixture("tone.flac")])?;

    println!("\n✓ QA-by-ear complete.");
    Ok(())
}

/// Play files through the desktop `play` command (needs the `playback` feature).
fn play_fixtures(files: &[String]) -> Result<(), String> {
    let mut args: Vec<String> = [
        "run",
        "-q",
        "-p",
        "soul-audio-cli",
        "--features",
        "playback",
        "--",
        "play",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    args.extend(files.iter().cloned());
    println!("+ cargo {}", args.join(" "));
    let status = Command::new(env!("CARGO"))
        .args(&args)
        .status()
        .map_err(|e| format!("spawning cargo: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("playback failed ({status})"))
    }
}
