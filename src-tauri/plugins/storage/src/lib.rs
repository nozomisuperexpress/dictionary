//! Access to the shared storage of an Android phone, so that dictionaries can
//! be read from whichever folder the user likes. Elsewhere there is nothing to
//! ask for, and all of it counts as allowed.

use serde::{Deserialize, Serialize};
use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime};

#[cfg(target_os = "android")]
const PLUGIN_IDENTIFIER: &str = "io.github.takasky85.storage";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    /// Whether files anywhere in shared storage may be read.
    pub granted: bool,
    /// The top folder of each storage volume.
    pub roots: Vec<String>,
}

pub struct Storage<R: Runtime> {
    #[cfg(target_os = "android")]
    handle: tauri::plugin::PluginHandle<R>,
    #[cfg(not(target_os = "android"))]
    _runtime: std::marker::PhantomData<fn() -> R>,
}

impl<R: Runtime> Storage<R> {
    #[cfg(target_os = "android")]
    pub fn status(&self) -> Result<Status, String> {
        self.handle
            .run_mobile_plugin("status", ())
            .map_err(|error| error.to_string())
    }

    /// Opens the phone's own screen where access is switched on.
    #[cfg(target_os = "android")]
    pub fn request(&self) -> Result<(), String> {
        self.handle
            .run_mobile_plugin::<serde::de::IgnoredAny>("request", ())
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// Matches the phone's status and navigation bars to the app.
    #[cfg(target_os = "android")]
    pub fn appearance(&self, dark: bool) -> Result<(), String> {
        #[derive(Serialize)]
        struct Arguments {
            dark: bool,
        }
        self.handle
            .run_mobile_plugin::<serde::de::IgnoredAny>("appearance", Arguments { dark })
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// Closes the app. It is kept here with the other things only Android's
    /// own code can do.
    #[cfg(target_os = "android")]
    pub fn quit(&self) -> Result<(), String> {
        self.handle
            .run_mobile_plugin::<serde::de::IgnoredAny>("quit", ())
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    #[cfg(not(target_os = "android"))]
    pub fn quit(&self) -> Result<(), String> {
        Ok(())
    }

    #[cfg(not(target_os = "android"))]
    pub fn appearance(&self, _dark: bool) -> Result<(), String> {
        Ok(())
    }

    #[cfg(not(target_os = "android"))]
    pub fn status(&self) -> Result<Status, String> {
        Ok(Status {
            granted: true,
            roots: Vec::new(),
        })
    }

    #[cfg(not(target_os = "android"))]
    pub fn request(&self) -> Result<(), String> {
        Ok(())
    }
}

pub trait StorageExt<R: Runtime> {
    fn storage(&self) -> &Storage<R>;
}

impl<R: Runtime, T: Manager<R>> StorageExt<R> for T {
    fn storage(&self) -> &Storage<R> {
        self.state::<Storage<R>>().inner()
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("storage")
        .setup(|app, _api| {
            #[cfg(target_os = "android")]
            let storage = Storage::<R> {
                handle: _api.register_android_plugin(PLUGIN_IDENTIFIER, "StoragePlugin")?,
            };
            #[cfg(not(target_os = "android"))]
            let storage = Storage::<R> {
                _runtime: std::marker::PhantomData,
            };
            app.manage(storage);
            Ok(())
        })
        .build()
}
