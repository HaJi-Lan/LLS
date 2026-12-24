use std::collections::HashSet;
use std::sync::Arc;

use super::{DiscoveryReport, TargetDiscovery};

pub fn discover_all(backends: &[Arc<dyn TargetDiscovery>]) -> DiscoveryReport {
    let mut candidates = Vec::new();
    let mut errors = Vec::new();
    let mut successful_kinds = HashSet::new();

    for backend in backends {
        let kind = backend.kind();
        match backend.discover() {
            Ok(mut found) => {
                successful_kinds.insert(kind);
                candidates.append(&mut found);
            }
            Err(error) => errors.push(error),
        }
    }

    DiscoveryReport {
        candidates,
        errors,
        successful_kinds,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::connections::{
        DiscoveryError, TargetCandidate, TargetDiscovery, TargetId, TargetKind,
    };

    use super::discover_all;

    struct FakeDiscovery {
        kind: TargetKind,
        result: Result<Vec<TargetCandidate>, DiscoveryError>,
    }

    impl TargetDiscovery for FakeDiscovery {
        fn kind(&self) -> TargetKind {
            self.kind
        }

        fn discover(&self) -> Result<Vec<TargetCandidate>, DiscoveryError> {
            self.result.clone()
        }
    }

    fn candidate(kind: TargetKind, id: TargetId) -> TargetCandidate {
        TargetCandidate {
            id,
            kind,
            title: "候选目标".into(),
            detail: String::new(),
            preview: None,
        }
    }

    #[test]
    fn one_backend_error_does_not_discard_other_candidates() {
        let adb = Arc::new(FakeDiscovery {
            kind: TargetKind::MumuAdb,
            result: Ok(vec![candidate(
                TargetKind::MumuAdb,
                TargetId::AdbSerial("127.0.0.1:16384".into()),
            )]),
        });
        let desktop = Arc::new(FakeDiscovery {
            kind: TargetKind::DesktopWindow,
            result: Err(DiscoveryError {
                kind: TargetKind::DesktopWindow,
                message: "枚举失败".into(),
            }),
        });

        let report = discover_all(&[adb, desktop]);

        assert_eq!(report.candidates.len(), 1);
        assert!(report.successful_kinds.contains(&TargetKind::MumuAdb));
        assert!(!report.successful_kinds.contains(&TargetKind::DesktopWindow));
        assert_eq!(report.errors.len(), 1);
    }

    #[test]
    fn successful_empty_discovery_is_distinct_from_an_error() {
        let desktop = Arc::new(FakeDiscovery {
            kind: TargetKind::DesktopWindow,
            result: Ok(Vec::new()),
        });

        let report = discover_all(&[desktop]);

        assert!(report.candidates.is_empty());
        assert!(report.successful_kinds.contains(&TargetKind::DesktopWindow));
        assert!(report.errors.is_empty());
    }
}
