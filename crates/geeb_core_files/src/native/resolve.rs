//! Working out the native directories at startup, from the settings, the
//! environment variables that override them, and whether Cargo is running
//! the cart.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use crate::{DirBaseNative, FilesIdentity, FilesNativeSettings, FilesSettings, FilesStartError};

/// The native directories, worked out once at startup. None has to exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedDirs {
    /// `/data/`'s directory.
    pub(crate) data: PathBuf,

    /// `/save/`'s directory. The NVRAM file sits beside it.
    pub(crate) save: PathBuf,

    /// The directory captures are written into.
    pub(crate) capture: PathBuf,
}

/// Where the bases that would leave the project point instead, when Cargo
/// runs the cart.
struct CargoDirs {
    /// The cart's package directory, from `CARGO_MANIFEST_DIR`: the
    /// executable's directory is in `target`, away from the cart's data.
    manifest: PathBuf,

    /// `appdata/<application>/` beside the executable, in `target`, so
    /// development saves stay out of the real per-user data directory and
    /// apart from an installed build's. `None` if the executable's directory
    /// is unknown, which leaves the real one.
    app_data: Option<PathBuf>,
}

impl ResolvedDirs {
    /// Resolves both mounts' directories and the capture directory for the
    /// cart `identity` names, from `settings`.
    ///
    /// `GEEB_DATA_DIR`, `GEEB_SAVE_DIR` and `GEEB_CAPTURE_DIR` override the
    /// settings as given: an absolute path as it is, a relative one from the
    /// working directory. Otherwise, when Cargo runs the cart, the
    /// `Executable` base is the cart's package directory, and the `AppData`
    /// base is `appdata/<application>/` beside the executable in `target`.
    ///
    /// # Errors
    ///
    /// Returns which directory couldn't be resolved and from what. None of
    /// them need exist: a read from a missing one is `NotFound`, and the
    /// first write into one creates it.
    pub(crate) fn from_settings(identity: &FilesIdentity, settings: FilesSettings) -> Result<Self, FilesStartError> {
        let exe_dir = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
        Self::from_environment(identity, settings, |name| std::env::var_os(name), exe_dir.as_deref())
    }

    /// Resolves as [`from_settings`](Self::from_settings) does, with the
    /// environment variables from `var` and the executable's directory as
    /// `exe_dir`, so tests can choose both.
    fn from_environment(
        identity: &FilesIdentity,
        settings: FilesSettings,
        var: impl Fn(&str) -> Option<OsString>,
        exe_dir: Option<&Path>,
    ) -> Result<Self, FilesStartError> {
        let FilesIdentity { qualifier, organization, application } = identity;
        let FilesNativeSettings { data_base, data_dir, save_base, save_dir, capture_base, capture_dir } =
            settings.on_native;
        let cargo = var("CARGO_MANIFEST_DIR").map(|manifest| CargoDirs {
            manifest: PathBuf::from(manifest),
            app_data: exe_dir.map(|dir| dir.join("appdata").join(application)),
        });

        let resolve =
            |mount: &'static str, env_var: &str, base: DirBaseNative, dir: PathBuf| {
                let (base, dir) = choose_dir(var(env_var), base, dir, cargo.as_ref());
                resolve_native_dir(base, &dir, qualifier, organization, application)
                    .ok_or(FilesStartError::Unresolved { mount, base, dir })
            };
        let resolved = Self {
            data: resolve("data", "GEEB_DATA_DIR", data_base, data_dir)?,
            save: resolve("save", "GEEB_SAVE_DIR", save_base, save_dir)?,
            capture: resolve("capture", "GEEB_CAPTURE_DIR", capture_base, capture_dir)?,
        };
        log::info!(
            "Files: data in {}, saves in {}, captures in {}",
            resolved.data.display(),
            resolved.save.display(),
            resolved.capture.display(),
        );
        Ok(resolved)
    }
}

/// Returns the base and directory to resolve: those from `env`, an
/// environment variable's value, if it's set and not empty, since an empty
/// one would quietly mean the working directory; otherwise the settings' `base`
/// and `dir`, moved into the project when `cargo` says Cargo is running the
/// cart. A relative directory is joined onto the Cargo directory; an
/// absolute one is left with its base, to fail as it would otherwise.
fn choose_dir(
    env: Option<OsString>,
    base: DirBaseNative,
    dir: PathBuf,
    cargo: Option<&CargoDirs>,
) -> (DirBaseNative, PathBuf) {
    if let Some(dir) = env.filter(|value| !value.is_empty()).map(PathBuf::from) {
        let base = if dir.is_absolute() { DirBaseNative::Absolute } else { DirBaseNative::Working };
        return (base, dir);
    }
    let instead = match (base, cargo) {
        (DirBaseNative::Executable, Some(cargo)) => Some(&cargo.manifest),
        (DirBaseNative::AppData, Some(cargo)) => cargo.app_data.as_ref(),
        _ => None,
    };
    match instead {
        Some(instead) if dir.is_relative() => (DirBaseNative::Absolute, instead.join(dir)),
        _ => (base, dir),
    }
}

/// Returns `dir` under `base`, or `None` if it can't be worked out: there's
/// no per-user data directory for the identity (no home directory), the
/// executable's or the working directory is unknown, or `dir` is absolute
/// with a base other than `Absolute`, or relative with `Absolute`.
fn resolve_native_dir(
    base: DirBaseNative,
    dir: &Path,
    qualifier: &str,
    organization: &str,
    application: &str,
) -> Option<PathBuf> {
    let base = match base {
        DirBaseNative::AppData => {
            directories::ProjectDirs::from(qualifier, organization, application)?.data_dir().to_path_buf()
        }
        DirBaseNative::Executable => std::env::current_exe().ok()?.parent()?.to_owned(),
        DirBaseNative::Working => std::env::current_dir().ok()?,
        DirBaseNative::Absolute => {
            if dir.is_absolute() {
                return Some(dir.to_owned());
            }
            return None;
        }
    };
    if dir.is_absolute() { None } else { Some(base.join(dir)) }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// A test cart's identity.
    fn identity() -> FilesIdentity {
        FilesIdentity { qualifier: "moe".to_owned(), organization: "geeb".to_owned(), application: "test".to_owned() }
    }

    /// Settings whose mounts are the absolute directories `data` and `save`.
    fn absolute(data: PathBuf, save: PathBuf) -> FilesSettings {
        FilesSettings {
            on_native: FilesNativeSettings {
                data_base: DirBaseNative::Absolute,
                data_dir: data,
                save_base: DirBaseNative::Absolute,
                save_dir: save,
                ..FilesNativeSettings::default()
            },
            ..FilesSettings::default()
        }
    }

    /// Resolves `settings` with only the environment variables in `vars` set,
    /// and the executable in `exe_dir`.
    fn resolve(
        settings: FilesSettings,
        vars: &[(&str, &Path)],
        exe_dir: &Path,
    ) -> Result<ResolvedDirs, FilesStartError> {
        let var = |name: &str| vars.iter().find(|(var, _)| *var == name).map(|(_, value)| value.as_os_str().to_owned());
        ResolvedDirs::from_environment(&identity(), settings, var, Some(exe_dir))
    }

    /// A pretend package directory and executable directory, which are never
    /// created.
    fn cargo_dirs() -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join("geeb-files-resolve");
        (root.join("carts").join("test"), root.join("target").join("debug"))
    }

    #[test]
    fn absolute_directories_resolve_as_given() {
        let data = std::env::temp_dir();
        let save = data.join("geeb-files-resolve-save");
        let resolved = resolve(absolute(data.clone(), save.clone()), &[], &data).expect("resolves");
        assert_eq!((resolved.data, resolved.save), (data, save));
    }

    #[test]
    fn a_relative_directory_with_an_absolute_base_is_unresolved() {
        let result = resolve(absolute(PathBuf::from("data/"), std::env::temp_dir()), &[], &std::env::temp_dir());
        assert!(matches!(
            result,
            Err(FilesStartError::Unresolved { mount: "data", base: DirBaseNative::Absolute, .. })
        ));
    }

    #[test]
    fn under_cargo_data_comes_from_the_package_and_saves_stay_in_target() {
        let (manifest, exe_dir) = cargo_dirs();
        let resolved =
            resolve(FilesSettings::default(), &[("CARGO_MANIFEST_DIR", &manifest)], &exe_dir).expect("resolves");
        assert_eq!(resolved.data, manifest.join("data/"));
        assert_eq!(resolved.save, exe_dir.join("appdata").join("test").join("save/"));
    }

    #[test]
    fn under_cargo_the_configured_directory_is_kept() {
        let (manifest, exe_dir) = cargo_dirs();
        let mut settings = FilesSettings::default();
        settings.on_native.data_dir = PathBuf::from("assets");
        let resolved = resolve(settings, &[("CARGO_MANIFEST_DIR", &manifest)], &exe_dir).expect("resolves");
        assert_eq!(resolved.data, manifest.join("assets"));
    }

    #[test]
    fn under_cargo_an_absolute_directory_fails_as_it_would_outside_cargo() {
        let (manifest, exe_dir) = cargo_dirs();
        let mut settings = FilesSettings::default();
        settings.on_native.data_dir = std::env::temp_dir();
        let result = resolve(settings, &[("CARGO_MANIFEST_DIR", &manifest)], &exe_dir);
        assert!(matches!(
            result,
            Err(FilesStartError::Unresolved { mount: "data", base: DirBaseNative::Executable, .. })
        ));
    }

    #[test]
    fn under_cargo_the_working_directory_is_left_alone() {
        let (manifest, exe_dir) = cargo_dirs();
        let resolved =
            resolve(FilesSettings::default(), &[("CARGO_MANIFEST_DIR", &manifest)], &exe_dir).expect("resolves");
        assert_eq!(resolved.capture, std::env::current_dir().expect("a working directory").join("captures/"));
    }

    #[test]
    fn outside_cargo_data_sits_beside_the_executable() {
        let (_, exe_dir) = cargo_dirs();
        let resolved = resolve(FilesSettings::default(), &[], &exe_dir).expect("resolves");
        let real_exe_dir = std::env::current_exe().expect("an executable").parent().expect("a directory").to_path_buf();
        assert_eq!(resolved.data, real_exe_dir.join("data/"));
        assert_ne!(resolved.save, exe_dir.join("appdata").join("test").join("save/"), "the real per-user directory");
    }

    #[test]
    fn environment_variables_win_as_given_even_under_cargo() {
        let (manifest, exe_dir) = cargo_dirs();
        let save = std::env::temp_dir().join("geeb-files-resolve-env-save");
        let vars =
            [("CARGO_MANIFEST_DIR", manifest.as_path()), ("GEEB_SAVE_DIR", &save), ("GEEB_DATA_DIR", Path::new("rel"))];
        let resolved = resolve(FilesSettings::default(), &vars, &exe_dir).expect("resolves");
        assert_eq!(resolved.save, save);
        assert_eq!(resolved.data, std::env::current_dir().expect("a working directory").join("rel"));
    }

    #[test]
    fn an_empty_environment_variable_counts_as_unset() {
        let (manifest, exe_dir) = cargo_dirs();
        let vars = [("CARGO_MANIFEST_DIR", manifest.as_path()), ("GEEB_DATA_DIR", Path::new(""))];
        let resolved = resolve(FilesSettings::default(), &vars, &exe_dir).expect("resolves");
        assert_eq!(resolved.data, manifest.join("data/"));
    }
}
