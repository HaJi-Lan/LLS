use std::collections::HashMap;

use super::{
    ConnectionError, DiscoveryError, DiscoveryReport, TargetCandidate, TargetConnector, TargetId,
    TargetKind, TargetSession,
};
use crate::profiles::ProfileStore;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindingError {
    ProfileNotFound,
    CandidateNotFound,
    TargetAlreadyBound { profile_id: u64 },
    TargetPreparationFailed(ConnectionError),
}

pub struct ConnectionManager {
    connectors: Vec<Box<dyn TargetConnector>>,
    candidates: HashMap<TargetId, TargetCandidate>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefreshSummary {
    pub candidates: Vec<TargetCandidate>,
    pub released: Vec<(u64, TargetId)>,
    pub errors: Vec<DiscoveryError>,
}

impl ConnectionManager {
    pub fn new(connectors: Vec<Box<dyn TargetConnector>>) -> Self {
        Self {
            connectors,
            candidates: HashMap::new(),
        }
    }

    pub fn refresh(&mut self, store: &mut ProfileStore, report: DiscoveryReport) -> RefreshSummary {
        for kind in &report.successful_kinds {
            self.candidates
                .retain(|_, candidate| candidate.kind != *kind);
        }
        for candidate in report.candidates {
            self.candidates.insert(candidate.id.clone(), candidate);
        }
        let mut released = Vec::new();
        for profile in store.profiles_mut() {
            if let Some(target) = profile.target.as_ref() {
                let checked = report.successful_kinds.contains(&target_kind(target));
                if checked && !self.candidates.contains_key(target) {
                    released.push((profile.id, target.clone()));
                    profile.target = None;
                }
            }
        }
        RefreshSummary {
            candidates: self.candidates(),
            released,
            errors: report.errors,
        }
    }

    pub fn bind(
        &self,
        store: &mut ProfileStore,
        profile_id: u64,
        target_id: &TargetId,
    ) -> Result<(), BindingError> {
        if !self.candidates.contains_key(target_id) {
            return Err(BindingError::CandidateNotFound);
        }
        if let Some(owner) = store
            .profiles()
            .iter()
            .find(|profile| profile.target.as_ref() == Some(target_id))
            .map(|profile| profile.id)
            .filter(|owner| *owner != profile_id)
        {
            return Err(BindingError::TargetAlreadyBound { profile_id: owner });
        }
        let profile = store
            .get_mut(profile_id)
            .ok_or(BindingError::ProfileNotFound)?;
        self.connector(target_id)
            .and_then(|connector| connector.prepare_binding(target_id))
            .map_err(BindingError::TargetPreparationFailed)?;
        profile.target = Some(target_id.clone());
        Ok(())
    }

    pub fn unbind(&self, store: &mut ProfileStore, profile_id: u64) -> Result<(), BindingError> {
        store
            .get_mut(profile_id)
            .ok_or(BindingError::ProfileNotFound)?
            .target = None;
        Ok(())
    }

    pub fn candidates(&self) -> Vec<TargetCandidate> {
        let mut candidates: Vec<_> = self.candidates.values().cloned().collect();
        candidates.sort_by(|left, right| left.id.cmp(&right.id));
        candidates
    }
    pub fn bound_target<'a>(
        &self,
        store: &'a ProfileStore,
        profile_id: u64,
    ) -> Option<&'a TargetId> {
        store
            .profiles()
            .iter()
            .find(|profile| profile.id == profile_id)?
            .target
            .as_ref()
    }
    pub fn connect(&self, target_id: &TargetId) -> Result<Box<dyn TargetSession>, ConnectionError> {
        self.connector(target_id)?.connect(target_id)
    }

    fn connector(&self, target_id: &TargetId) -> Result<&dyn TargetConnector, ConnectionError> {
        self.connectors
            .iter()
            .find(|connector| connector.kind() == target_kind(target_id))
            .map(Box::as_ref)
            .ok_or_else(|| ConnectionError::new("连接后端不可用"))
    }
}

fn target_kind(id: &TargetId) -> TargetKind {
    match id {
        TargetId::AdbSerial(_) => TargetKind::MumuAdb,
        TargetId::DesktopWindow { .. } => TargetKind::DesktopWindow,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{BindingError, ConnectionManager};
    use crate::connections::{
        ConnectionError, DiscoveryError, DiscoveryReport, TargetCandidate, TargetConnector,
        TargetId, TargetKind, TargetSession,
    };
    use crate::profiles::ProfileStore;

    struct TestConnector;

    impl TargetConnector for TestConnector {
        fn kind(&self) -> TargetKind {
            TargetKind::DesktopWindow
        }

        fn prepare_binding(&self, id: &TargetId) -> Result<(), ConnectionError> {
            if *id == candidate(102).id {
                return Err(ConnectionError::new("无法校准窗口"));
            }
            Ok(())
        }

        fn connect(&self, _: &TargetId) -> Result<Box<dyn TargetSession>, ConnectionError> {
            unreachable!("binding tests do not start sessions")
        }
    }

    #[test]
    fn failed_window_calibration_preserves_the_previous_binding() {
        let mut store = ProfileStore::default();
        let profile = store.create("A".into(), "soul_run".into(), 10);
        let mut manager = ConnectionManager::new(vec![Box::new(TestConnector)]);
        let previous = candidate(100);
        let invalid = candidate(102);
        manager.refresh(
            &mut store,
            report(vec![previous.clone(), invalid.clone()], true),
        );
        manager.bind(&mut store, profile, &previous.id).unwrap();

        let result = manager.bind(&mut store, profile, &invalid.id);
        assert!(matches!(
            result,
            Err(BindingError::TargetPreparationFailed(_))
        ));
        assert_eq!(manager.bound_target(&store, profile), Some(&previous.id));
    }

    fn candidate(hwnd: isize) -> TargetCandidate {
        TargetCandidate {
            id: TargetId::DesktopWindow { pid: 42, hwnd },
            kind: TargetKind::DesktopWindow,
            title: format!("Game {hwnd}"),
            detail: String::new(),
            preview: None,
        }
    }

    fn report(candidates: Vec<TargetCandidate>, successful: bool) -> DiscoveryReport {
        DiscoveryReport {
            candidates,
            errors: Vec::new(),
            successful_kinds: if successful {
                HashSet::from([TargetKind::DesktopWindow])
            } else {
                HashSet::new()
            },
        }
    }

    #[test]
    fn bindings_are_exclusive_and_each_profile_can_use_a_different_target() {
        let mut store = ProfileStore::default();
        let first_profile = store.create("A".into(), "soul_run".into(), 10);
        let second_profile = store.create("B".into(), "soul_run".into(), 10);
        let first_target = candidate(100).id;
        let second_target = candidate(101).id;
        let mut manager = ConnectionManager::new(vec![Box::new(TestConnector)]);
        manager.refresh(
            &mut store,
            report(vec![candidate(100), candidate(101)], true),
        );

        manager
            .bind(&mut store, first_profile, &first_target)
            .unwrap();
        assert_eq!(
            manager.bind(&mut store, second_profile, &first_target),
            Err(BindingError::TargetAlreadyBound {
                profile_id: first_profile
            })
        );
        manager
            .bind(&mut store, second_profile, &second_target)
            .unwrap();

        assert_eq!(
            manager.bound_target(&store, first_profile),
            Some(&first_target)
        );
        assert_eq!(
            manager.bound_target(&store, second_profile),
            Some(&second_target)
        );
    }

    #[test]
    fn refresh_releases_only_targets_from_successfully_checked_backends() {
        let mut store = ProfileStore::default();
        let profile_id = store.create("A".into(), "soul_run".into(), 10);
        let target = candidate(100).id;
        let mut manager = ConnectionManager::new(vec![Box::new(TestConnector)]);
        manager.refresh(&mut store, report(vec![candidate(100)], true));
        manager.bind(&mut store, profile_id, &target).unwrap();

        let summary = manager.refresh(
            &mut store,
            DiscoveryReport {
                candidates: Vec::new(),
                errors: vec![DiscoveryError {
                    kind: TargetKind::DesktopWindow,
                    message: "Enumeration failed".into(),
                }],
                successful_kinds: HashSet::new(),
            },
        );
        assert!(summary.released.is_empty());
        assert_eq!(manager.bound_target(&store, profile_id), Some(&target));

        let summary = manager.refresh(&mut store, report(Vec::new(), true));
        assert_eq!(summary.released, vec![(profile_id, target)]);
        assert_eq!(manager.bound_target(&store, profile_id), None);
    }

    #[test]
    fn failed_backend_refresh_keeps_its_candidate_and_binding() {
        let mut store = ProfileStore::default();
        let profile_id = store.create("A".into(), "soul_run".into(), 10);
        let target = candidate(100).id;
        let mut manager = ConnectionManager::new(vec![Box::new(TestConnector)]);
        manager.refresh(&mut store, report(vec![candidate(100)], true));
        manager.bind(&mut store, profile_id, &target).unwrap();

        let summary = manager.refresh(
            &mut store,
            DiscoveryReport {
                candidates: Vec::new(),
                errors: vec![DiscoveryError {
                    kind: TargetKind::DesktopWindow,
                    message: "Enumeration failed".into(),
                }],
                successful_kinds: HashSet::new(),
            },
        );

        assert_eq!(summary.candidates.len(), 1);
        assert!(summary.released.is_empty());
        assert_eq!(manager.bound_target(&store, profile_id), Some(&target));
    }

    #[test]
    fn rebinding_a_profile_replaces_its_previous_target() {
        let mut store = ProfileStore::default();
        let profile_id = store.create("A".into(), "soul_run".into(), 10);
        let first_target = candidate(100).id;
        let second_target = candidate(101).id;
        let mut manager = ConnectionManager::new(vec![Box::new(TestConnector)]);
        manager.refresh(
            &mut store,
            report(vec![candidate(100), candidate(101)], true),
        );
        manager.bind(&mut store, profile_id, &first_target).unwrap();
        manager
            .bind(&mut store, profile_id, &second_target)
            .unwrap();
        assert_eq!(
            manager.bound_target(&store, profile_id),
            Some(&second_target)
        );
    }
}
