//! Local WMI only. No shell, query language, dynamic method names or scripts.
use anyhow::{Context, Result, ensure};
use windows::{
    Win32::System::{Com::*, Variant::VARIANT, Wmi::*},
    core::{BSTR, PCWSTR, w},
};

fn get(wmi: &IWbemServices, path: &BSTR) -> Result<IWbemClassObject> {
    let mut object = None;
    // SAFETY: COM is initialized on this thread and the synchronous call
    // fills a live, initially empty interface slot.
    unsafe {
        wmi.GetObject(
            path,
            WBEM_FLAG_RETURN_WBEM_COMPLETE,
            None,
            Some(&mut object),
            None,
        )?
    };
    object.context("Missing WMI object")
}

fn property(object: &IWbemClassObject, name: PCWSTR) -> Result<VARIANT> {
    let mut value = VARIANT::default();
    // SAFETY: callers pass static wide strings and a valid output variant.
    unsafe { object.Get(name, 0, &mut value, None, None)? };
    Ok(value)
}

#[derive(Debug)]
pub struct ProviderError(pub u32);

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Provider {}", self.0)
    }
}

impl std::error::Error for ProviderError {}

pub struct Snapshot {
    wmi: IWbemServices,
    path: Option<BSTR>,
    pub id: String,
}

impl Snapshot {
    pub fn create(volume: &str) -> Result<Self> {
        // SAFETY: the helper has a single COM apartment and exits after one
        // request. All COM arguments live through their synchronous calls.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let empty = BSTR::new();
            let wmi = locator.ConnectServer(
                &BSTR::from(r"ROOT\CIMV2"),
                &empty,
                &empty,
                &empty,
                0,
                &empty,
                None,
            )?;
            // RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE on the local WMI proxy.
            CoSetProxyBlanket(
                &wmi,
                10,
                0,
                PCWSTR::null(),
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )?;
            let class = BSTR::from("Win32_ShadowCopy");
            let mut signature = None;
            get(&wmi, &class)?.GetMethod(w!("Create"), 0, &mut signature, std::ptr::null_mut())?;
            let input = signature
                .context("Missing Create signature")?
                .SpawnInstance(0)?;
            input.Put(w!("Volume"), 0, &VARIANT::from(volume), 0)?;
            input.Put(w!("Context"), 0, &VARIANT::from("ClientAccessible"), 0)?;
            let mut result = None;
            wmi.ExecMethod(
                &class,
                &BSTR::from("Create"),
                WBEM_FLAG_RETURN_WBEM_COMPLETE,
                None,
                &input,
                Some(&mut result),
                None,
            )?;
            let result = result.context("Missing VSS result")?;
            let code = u32::try_from(&property(&result, w!("ReturnValue"))?)?;
            ensure!(code == 0, ProviderError(code));
            let id = BSTR::try_from(&property(&result, w!("ShadowID"))?)?.to_string();
            ensure!(
                id.len() == 38
                    && id.starts_with('{')
                    && id.ends_with('}')
                    && id[1..37]
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() || b == b'-'),
                "Invalid VSS ID"
            );
            let path = Some(BSTR::from(format!("Win32_ShadowCopy.ID=\"{id}\"")));
            Ok(Self { wmi, path, id })
        }
    }

    pub fn device(&self) -> Result<String> {
        let object = get(&self.wmi, self.path.as_ref().context("Already released")?)?;
        Ok(BSTR::try_from(&property(&object, w!("DeviceObject"))?)?.to_string())
    }

    pub fn release(&mut self) -> Result<()> {
        if let Some(path) = &self.path {
            // SAFETY: only the ID returned by this process's Create is used.
            unsafe {
                self.wmi
                    .DeleteInstance(path, WBEM_FLAG_RETURN_WBEM_COMPLETE, None, None)?
            };
            self.path = None;
        }
        Ok(())
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        let _ = self.release();
    }
}
