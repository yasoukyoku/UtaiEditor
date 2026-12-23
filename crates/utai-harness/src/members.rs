// SPDX-License-Identifier: GPL-3.0-or-later
//! Membership capture never owns a job or a process-ending right.
use crate::{Deadline, Result, client::Client, process::creation_time};
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::Duration,
};
use utai_protocol::{
    methods::DiagJobMembersMethod,
    types::{Empty, JobMember, JobMembers},
};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

#[derive(Clone, Debug)]
pub struct ExpectedProgram {
    pub image: String,
    pub count: usize,
    minimum: bool,
}
impl ExpectedProgram {
    pub fn new(image: &str, count: usize) -> Self {
        Self {
            image: image.into(),
            count,
            minimum: false,
        }
    }
    pub fn at_least(image: &str, count: usize) -> Self {
        Self {
            image: image.into(),
            count,
            minimum: true,
        }
    }
}
/// This type intentionally does not expose a handle that could be passed to cleanup.
#[derive(Debug)]
pub struct HeldMember {
    handle: OwnedHandle,
    pub pid: u32,
    pub start: String,
    pub image: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberIdentity {
    pub pid: u32,
    pub start: String,
    pub image: String,
}
/// What one open of an answered identity found.
#[derive(Debug)]
pub enum Opened {
    Held(HeldMember),
    /// Windows no longer knows the pid, or the process has ended.
    Gone,
    /// The pid names a process with another creation time.
    Differs,
}
/// The opener of every capture outside the tests: rights to query and wait, none to end.
pub fn open_process(pid: u32) -> io::Result<OwnedHandle> {
    // SAFETY: Open once for identity and waiting only, without any ending right.
    let raw = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        )
    };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Successful OpenProcess transferred one newly owned handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}
impl HeldMember {
    pub fn identity(&self) -> MemberIdentity {
        MemberIdentity {
            pid: self.pid,
            start: self.start.clone(),
            image: self.image.clone(),
        }
    }
    pub fn open(
        member: &JobMember,
        open: impl Fn(u32) -> io::Result<OwnedHandle>,
        wait: &Deadline,
    ) -> Result<Opened> {
        let handle = match open(member.pid) {
            Ok(handle) => handle,
            // ERROR_INVALID_PARAMETER is Windows' already-gone process result.
            Err(error) if error.raw_os_error() == Some(87) => return Ok(Opened::Gone),
            Err(error) => return Err(wait.os("OpenProcess job member", error)),
        };
        let start = creation_time(handle.as_raw_handle(), wait)?;
        if start != member.process_start_time {
            return Ok(Opened::Differs);
        }
        let image = member
            .image_name
            .as_deref()
            .unwrap_or("unknown")
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("unknown")
            .to_string();
        let held = Self {
            handle,
            pid: member.pid,
            start,
            image,
        };
        if held.ended(wait)? {
            Ok(Opened::Gone)
        } else {
            Ok(Opened::Held(held))
        }
    }
    pub fn ended(&self, wait: &Deadline) -> Result<bool> {
        // SAFETY: This retained handle grants synchronization and identifies the same process forever.
        match unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(wait.os(
                "WaitForSingleObject job member",
                std::io::Error::last_os_error(),
            )),
        }
    }
    /// Whether its end has at least begun: from then on Windows gives an exit code. The last thread clears the process
    /// up at its own priority. In a web engine that is often a background thread, which took up to 13 s on a busy machine.
    pub fn end_begun(&self, wait: &Deadline) -> Result<bool> {
        let mut code = 0;
        // SAFETY: This retained handle grants the query, and the output is live.
        if unsafe { GetExitCodeProcess(self.handle.as_raw_handle(), &mut code) } == 0 {
            return Err(wait.os(
                "GetExitCodeProcess job member",
                std::io::Error::last_os_error(),
            ));
        }
        Ok(code != STILL_ACTIVE as u32)
    }
}

#[derive(Debug)]
pub struct HeldMembers {
    pub members: Vec<HeldMember>,
    expected: Vec<ExpectedProgram>,
}
fn complete_identities(answer: &JobMembers, wait: &Deadline) -> Result<BTreeSet<(u32, String)>> {
    if let Some(skipped) = answer.skipped.first() {
        let mut error = wait.coded(&skipped.error);
        error.detail = format!(
            "diag.jobMembers skipped is not empty; membership is incomplete; {}",
            error.detail
        );
        return Err(error);
    }
    let identities: BTreeSet<_> = answer
        .members
        .iter()
        .map(|m| (m.pid, m.process_start_time.clone()))
        .collect();
    if identities.len() != answer.members.len() {
        return Err(wait.fail("diag.jobMembers repeated an identity"));
    }
    Ok(identities)
}
impl HeldMembers {
    pub fn capture(
        client: &mut Client,
        expected: &[ExpectedProgram],
        wait: &Deadline,
    ) -> Result<Self> {
        Self::capture_with(client, expected, open_process, wait)
    }
    pub fn capture_with(
        client: &mut Client,
        expected: &[ExpectedProgram],
        open: impl Fn(u32) -> io::Result<OwnedHandle>,
        wait: &Deadline,
    ) -> Result<Self> {
        if expected.is_empty() || expected.iter().any(|p| p.count == 0) {
            return Err(wait.fail("expected programs must be nonempty with positive counts"));
        }
        let mut opened: BTreeMap<(u32, String), Option<HeldMember>> = BTreeMap::new();
        let mut previous: Option<BTreeSet<(u32, String)>> = None;
        loop {
            wait.check()?;
            let answer = client.call::<DiagJobMembersMethod>(&Empty {}, wait)?.value;
            let identities = complete_identities(&answer, wait)?;
            let mut differs = None;
            for member in &answer.members {
                let key = (member.pid, member.process_start_time.clone());
                if let Entry::Vacant(entry) = opened.entry(key) {
                    match HeldMember::open(member, &open, wait)? {
                        Opened::Held(held) => {
                            entry.insert(Some(held));
                        }
                        Opened::Gone => {
                            entry.insert(None);
                        }
                        // The member may have ended and left its pid to another process: not kept,
                        // so that the next round opens it again.
                        Opened::Differs => differs = Some(member.pid),
                    }
                }
            }
            if previous.as_ref() == Some(&identities) {
                // Both answers of the stable pair list the identity that no open could confirm.
                if let Some(pid) = differs {
                    return Err(wait.fail(format!("job member identity differs: pid {pid}")));
                }
                // Preserve earlier members too, including helpers that ended during stabilization.
                let members = opened.into_values().flatten().collect();
                let held = Self {
                    members,
                    expected: expected.to_vec(),
                };
                held.check_expected_alive(wait)?;
                return Ok(held);
            }
            previous = Some(identities);
            wait.pause()?;
        }
    }
    /// Run immediately before ending the guardian as well as after capture.
    pub fn check_expected_alive(&self, wait: &Deadline) -> Result<()> {
        if self.members.is_empty() {
            return Err(wait.fail("held member set is empty"));
        }
        for expected in &self.expected {
            let named: Vec<_> = self
                .members
                .iter()
                .filter(|m| m.image.eq_ignore_ascii_case(&expected.image))
                .collect();
            if (!expected.minimum && named.len() != expected.count)
                || (expected.minimum && named.len() < expected.count)
            {
                return Err(wait.fail(format!(
                    "expected {} count {}, held {}",
                    expected.image,
                    expected.count,
                    named.len()
                )));
            }
            let mut alive = 0;
            for member in named {
                if member.ended(wait)? {
                    if expected.minimum {
                        continue;
                    }
                    return Err(wait.fail(format!(
                        "expected {} ended before guardian: pid {}, start {}",
                        member.image, member.pid, member.start
                    )));
                }
                alive += 1;
            }
            if expected.minimum && alive < expected.count {
                return Err(wait.fail(format!(
                    "expected {} at least {} alive, found {alive}",
                    expected.image, expected.count
                )));
            }
        }
        Ok(())
    }
    /// All members share this deadline; no pid is opened or looked up here. Returns those that still run then, without
    /// those that Windows has yet to clear up.
    pub fn wait_ended(&self, wait: &Deadline) -> Result<Vec<&HeldMember>> {
        loop {
            let mut survivors = Vec::new();
            for member in &self.members {
                if !member.ended(wait)? {
                    survivors.push(member);
                }
            }
            if survivors.is_empty() {
                return Ok(survivors);
            }
            if wait.remaining().is_zero() {
                let mut running = Vec::new();
                for member in survivors {
                    if !member.end_begun(wait)? {
                        running.push(member);
                    }
                }
                return Ok(running);
            }
            // Expiration is the result of this check: return the actual remaining identities.
            let _ = wait.pause();
        }
    }
    pub fn after_guardian_deadline(overall: &Deadline) -> Deadline {
        overall.capped(
            "survivors",
            "all held job member handles signalled",
            Duration::from_secs(10),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use utai_protocol::types::JobMemberSkip;
    fn wait() -> Deadline {
        Deadline::after(
            "members",
            "complete stable member identities",
            Duration::from_secs(2),
        )
    }
    fn member() -> JobMember {
        JobMember {
            pid: 7,
            process_start_time: "1".into(),
            in_our_job: true,
            in_any_job: true,
            image_name: Some("child.exe".into()),
            private_bytes: None,
            errors: vec![],
        }
    }
    #[test]
    fn skipped_answers_and_duplicate_identities_each_fail_their_own_check() {
        let mut answer = JobMembers {
            members: vec![member()],
            skipped: vec![],
        };
        assert_eq!(complete_identities(&answer, &wait()).unwrap().len(), 1);
        answer.skipped.push(JobMemberSkip {
            pid: 8,
            error: utai_ipc::connection_failed("guardian", 5, "OpenProcess: Win32 5"),
        });
        let error = complete_identities(&answer, &wait()).unwrap_err();
        assert!(error.detail.contains("skipped") && error.detail.contains("OpenProcess: Win32 5"));
        answer.skipped.clear();
        answer.members.push(member());
        assert!(
            complete_identities(&answer, &wait())
                .unwrap_err()
                .detail
                .contains("repeated an identity")
        );
    }
    #[test]
    fn an_empty_held_set_cannot_prove_containment() {
        let held = HeldMembers {
            members: vec![],
            expected: vec![ExpectedProgram::new("child.exe", 1)],
        };
        assert_eq!(
            held.check_expected_alive(&wait()).unwrap_err().detail,
            "held member set is empty"
        );
    }
    #[test]
    fn an_opened_handle_must_match_the_answered_creation_time() {
        let mut member = member();
        member.pid = std::process::id();
        let actual = crate::client::hello(&wait())
            .unwrap()
            .process_start_time
            .parse::<u64>()
            .unwrap();
        member.process_start_time = (actual + 1).to_string();
        assert!(matches!(
            HeldMember::open(&member, open_process, &wait()).unwrap(),
            Opened::Differs
        ));
    }
}
