// SPDX-License-Identifier: GPL-3.0-or-later
//! The two input methods of Windows that the checks type with, and how one becomes the active one.
use crate::{Failure, guard::Permit};
use serde_json::{Value, json};
use std::{ffi::c_void, ptr};
use windows::{
    Win32::UI::{
        Input::KeyboardAndMouse::HKL,
        TextServices::{
            CLSID_TF_InputProcessorProfiles, GUID_TFCAT_TIP_KEYBOARD, ITfInputProcessorProfileMgr,
            TF_INPUTPROCESSORPROFILE, TF_IPP_FLAG_ENABLED, TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
            TF_IPPMF_FORSESSION, TF_PROFILETYPE_INPUTPROCESSOR,
        },
    },
    core::{GUID, Interface},
};
use windows_sys::{
    Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    },
    core::GUID as SysGuid,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Ja,
    Zh,
}
impl Language {
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Ja, Self::Zh]
            .into_iter()
            .find(|language| language.name() == name)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Ja => "ja",
            Self::Zh => "zh",
        }
    }
    pub fn id(self) -> u16 {
        match self {
            Self::Ja => 0x0411,
            Self::Zh => 0x0804,
        }
    }
    /// The class and the profile of the input method: Microsoft IME and Microsoft Pinyin.
    fn guids(self) -> [GUID; 2] {
        match self {
            Self::Ja => [
                GUID::from_u128(0x03B5835F_F03C_411B_9CE2_AA23E1171E36),
                GUID::from_u128(0xA76C93D9_5523_4E90_AAFA_4DB112F9AC76),
            ],
            Self::Zh => [
                GUID::from_u128(0x81D4E9C9_1D3B_41BC_9E6C_4B40BF79E35E),
                GUID::from_u128(0xFA550B04_5AD7_411F_A5AC_CA038EC515D7),
            ],
        }
    }
}

/// What Windows can give keys to: an input method, or else a keyboard layout alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    input_method: bool,
    language: u16,
    guids: [GUID; 2],
    pub enabled: bool,
}
impl Profile {
    pub fn is(&self, language: Language) -> bool {
        self.language == language.id() && self.guids == language.guids()
    }
    #[cfg(test)]
    pub fn enabled(language: Language) -> Self {
        Self {
            input_method: true,
            language: language.id(),
            guids: language.guids(),
            enabled: true,
        }
    }
    /// Another input method of the same language.
    #[cfg(test)]
    pub fn foreign(language: Language) -> Self {
        Self {
            guids: [GUID::from_u128(1); 2],
            ..Self::enabled(language)
        }
    }
}
impl From<&TF_INPUTPROCESSORPROFILE> for Profile {
    fn from(profile: &TF_INPUTPROCESSORPROFILE) -> Self {
        Self {
            input_method: profile.dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR,
            language: profile.langid,
            guids: [profile.clsid, profile.guidProfile],
            enabled: profile.dwFlags & TF_IPP_FLAG_ENABLED != 0,
        }
    }
}

/// The profile that gets the keys of this thread, as far as Windows says; `None` is its answer that there is none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Active(pub Result<Option<Profile>, Failure>);
impl Active {
    /// Reads the answer of `GetActiveProfile`. 1 means that no profile was found or is active.
    fn new(code: i32, profile: &TF_INPUTPROCESSORPROFILE) -> Self {
        Self(match code {
            0 => Ok(Some(profile.into())),
            1.. => Ok(None),
            _ => Err(failed("GetActiveProfile", code)),
        })
    }
    pub fn is(&self, language: Language) -> bool {
        matches!(self.0, Ok(Some(profile)) if profile.is(language))
    }
    /// What the output says of it. Which input method a foreign one is stays out.
    pub fn line(&self, wanted: Language) -> Value {
        match self.0 {
            Ok(Some(profile)) => json!({
                "kind": if profile.input_method { "inputMethod" } else { "layout" },
                "language": format!("0x{:04X}", profile.language),
                "wanted": profile.is(wanted),
            }),
            Ok(None) => Value::Null,
            Err(failure) => json!({"error": failure.to_string()}),
        }
    }
}

pub struct Methods(ITfInputProcessorProfileMgr);
impl Methods {
    /// Joins the calling thread to an apartment of its own for the rest of the program.
    pub fn new() -> Result<Self, Failure> {
        // SAFETY: Makes this thread an apartment; a second call on it only counts.
        let joined = unsafe { CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        if joined < 0 {
            return Err(failed("CoInitializeEx", joined));
        }
        let sys = |guid: GUID| SysGuid::from_u128(guid.to_u128());
        let mut manager: *mut c_void = ptr::null_mut();
        // SAFETY: The interface that is asked for is that of the pointer's owner below.
        let made = unsafe {
            CoCreateInstance(
                &sys(CLSID_TF_InputProcessorProfiles),
                ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &sys(ITfInputProcessorProfileMgr::IID),
                &mut manager,
            )
        };
        if made < 0 || manager.is_null() {
            return Err(failed("CoCreateInstance", made));
        }
        // SAFETY: A new reference to exactly this interface.
        Ok(Self(unsafe {
            ITfInputProcessorProfileMgr::from_raw(manager)
        }))
    }

    /// The input methods that Windows lists for the user.
    pub fn list(&self) -> Result<Vec<Profile>, Failure> {
        let failed = |call| move |error: windows::core::Error| failed(call, error.code().0);
        // SAFETY: 0 asks for every language.
        let profiles = unsafe { self.0.EnumProfiles(0) }.map_err(failed("EnumProfiles"))?;
        let mut listed = Vec::new();
        loop {
            let mut one = [TF_INPUTPROCESSORPROFILE::default()];
            let mut count = 0;
            // SAFETY: A writable array of one, and a writable count.
            unsafe { profiles.Next(&mut one, &mut count) }.map_err(failed("Next"))?;
            if count == 0 {
                return Ok(listed);
            }
            let profile = Profile::from(&one[0]);
            if profile.input_method {
                listed.push(profile);
            }
        }
    }

    /// Asks through the table, because the method of the `windows` crate takes 1 for a success, as in `activate`.
    pub fn active(&self) -> Active {
        let mut profile = TF_INPUTPROCESSORPROFILE::default();
        // SAFETY: Calls the interface that this value holds, with a live category and a writable profile.
        let code = unsafe {
            (self.0.vtable().GetActiveProfile)(
                self.0.as_raw(),
                &GUID_TFCAT_TIP_KEYBOARD,
                &mut profile,
            )
        };
        Active::new(code.0, &profile)
    }

    /// Asks for the input method in the whole session and gives the HRESULT. Only 0 is a success: 1 means that the user
    /// has not enabled it, and the method of the `windows` crate would hide that.
    pub fn activate(&self, _permit: &Permit, language: Language) -> i32 {
        let [class, profile] = language.guids();
        // SAFETY: Calls the interface that this value holds, with two live GUIDs and without a layout, as an input
        // method wants it.
        unsafe {
            (self.0.vtable().ActivateProfile)(
                self.0.as_raw(),
                TF_PROFILETYPE_INPUTPROCESSOR,
                language.id(),
                &class,
                &profile,
                HKL(ptr::null_mut()),
                TF_IPPMF_FORSESSION | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
            )
        }
        .0
    }
}

fn failed(call: &'static str, code: i32) -> Failure {
    Failure {
        call,
        number: code as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::TextServices::TF_PROFILETYPE_KEYBOARDLAYOUT;

    #[test]
    fn the_answer_about_the_active_profile_tells_its_cases_apart() {
        let [clsid, profile] = Language::Ja.guids();
        let method = TF_INPUTPROCESSORPROFILE {
            dwProfileType: TF_PROFILETYPE_INPUTPROCESSOR,
            langid: 0x0411,
            clsid,
            guidProfile: profile,
            ..Default::default()
        };
        let layout = TF_INPUTPROCESSORPROFILE {
            dwProfileType: TF_PROFILETYPE_KEYBOARDLAYOUT,
            langid: 0x0409,
            ..Default::default()
        };
        let said = |kind: &str, language: &str, wanted: bool| json!({"kind": kind, "language": language, "wanted": wanted});
        for (code, profile, wanted, line) in [
            (0, method, Language::Ja, said("inputMethod", "0x0411", true)),
            (
                0,
                method,
                Language::Zh,
                said("inputMethod", "0x0411", false),
            ),
            (0, layout, Language::Ja, said("layout", "0x0409", false)),
            (1, method, Language::Ja, Value::Null),
            (
                0x8000_4005_u32 as i32,
                method,
                Language::Ja,
                json!({"error": "GetActiveProfile: 0x80004005"}),
            ),
        ] {
            let active = Active::new(code, &profile);
            assert_eq!(active.line(wanted), line);
            assert_eq!(active.is(wanted), line["wanted"] == true, "{line}");
        }
    }
}
