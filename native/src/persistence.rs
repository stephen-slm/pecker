use pecker::session::ChangedFileResponse;

use crate::{
    model::{Draft, Store},
    threads::Thread,
};

#[derive(Clone)]
pub(crate) enum SaveJob {
    Conversation(Thread),
    Draft(Draft),
    ReviewMark {
        file: ChangedFileResponse,
        scope: Option<String>,
        reviewed: bool,
    },
}

impl SaveJob {
    pub fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Conversation(a), Self::Conversation(b)) => a.id == b.id,
            (Self::Draft(_), Self::Draft(_)) => true,
            (
                Self::ReviewMark {
                    file: a, scope: sa, ..
                },
                Self::ReviewMark {
                    file: b, scope: sb, ..
                },
            ) => a.file.path == b.file.path && sa == sb,
            _ => false,
        }
    }

    pub fn run(&self, store: Option<&Store>) -> Result<Option<Thread>, String> {
        match self {
            Self::Conversation(thread) => {
                let saved = match store {
                    Some(store) => store.save_thread(thread).map_err(|e| e.to_string())?,
                    None => thread.clone(),
                };
                Ok(Some(saved))
            }
            Self::Draft(draft) => {
                if let Some(store) = store {
                    store.save_draft(draft).map_err(|e| e.to_string())?;
                }
                Ok(None)
            }
            Self::ReviewMark {
                file,
                scope,
                reviewed,
            } => {
                if let Some(store) = store {
                    store
                        .mark_reviewed(file, scope.as_deref(), *reviewed)
                        .map_err(|e| e.to_string())?;
                }
                Ok(None)
            }
        }
    }
}
