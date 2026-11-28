//! Mail-only panic containment. Never record a panic payload, credentials or server responses.
use std::{
    cell::RefCell,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::Once,
};
struct Trace {
    operation: &'static str,
    phase: &'static str,
    site: Option<String>,
}
thread_local! { static TRACE:RefCell<Option<Trace>>=const{RefCell::new(None)}; }
static HOOK: Once = Once::new();
fn install_hook() {
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let handled = TRACE
                .try_with(|slot| {
                    let Ok(mut slot) = slot.try_borrow_mut() else {
                        return false;
                    };
                    if let Some(trace) = slot.as_mut() {
                        trace.site = info.location().map(|location| {
                            let path = std::path::Path::new(location.file());
                            let package = path
                                .parent()
                                .and_then(|p| p.parent())
                                .and_then(|p| p.file_name())
                                .unwrap_or_default()
                                .to_string_lossy();
                            format!(
                                "{package}/{}:{}",
                                path.file_name().unwrap_or_default().to_string_lossy(),
                                location.line()
                            )
                        });
                        record(&format!(
                            "{}: {} ({})",
                            trace.operation,
                            trace.phase,
                            trace.site.as_deref().unwrap_or("unknown")
                        ));
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if !handled {
                previous(info);
            }
        }));
    });
}
pub(super) fn phase(phase: &'static str) {
    TRACE.with(|slot| {
        if let Some(trace) = slot.borrow_mut().as_mut() {
            trace.phase = phase;
        }
    });
}
pub fn guarded<T>(
    operation: &'static str,
    job: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    install_hook();
    let prior = TRACE.with(|slot| {
        slot.replace(Some(Trace {
            operation,
            phase: "准备任务",
            site: None,
        }))
    });
    let result = catch_unwind(AssertUnwindSafe(job));
    let trace = TRACE
        .with(|slot| slot.replace(prior))
        .expect("mail trace scope");
    match result {
        Ok(result) => result,
        Err(_) => {
            let site = trace.site.as_deref().unwrap_or("unknown");
            let action = if trace.operation == "发送邮件" {
                "发送状态未确认，请先检查已发送文件夹，避免重复发送。"
            } else {
                "可重试；若重复出现，请保留此错误位置。"
            };
            Err(format!(
                "{}在「{}」阶段异常中断（{site}）。{action}",
                trace.operation, trace.phase
            ))
        }
    }
}
#[cfg(not(test))]
fn record(diagnostic: &str) {
    use std::io::Write;
    let root = crate::settings::data_dir().join("mail");
    if std::fs::create_dir_all(&root).is_err() {
        return;
    }
    let path = root.join("diagnostics.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1024 * 1024) {
        let _ = std::fs::write(&path, []);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{} {diagnostic}", super::epoch());
    }
}
#[cfg(test)]
fn record(_: &str) {}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn worker_panics_return_phase_and_site_without_sensitive_payload() {
        let result = guarded::<()>("登录邮箱", || {
            phase("读取文件夹");
            panic!("password-and-server-payload-must-not-leak")
        });
        let error = result.unwrap_err();
        assert!(error.contains("读取文件夹"));
        assert!(error.contains("diagnostics.rs"));
        assert!(!error.contains("must-not-leak"));
        assert_eq!(guarded("test", || Ok(7)).unwrap(), 7);
    }
    #[test]
    fn send_panics_do_not_encourage_duplicate_delivery() {
        let error = guarded::<()>("发送邮件", || panic!("private")).unwrap_err();
        assert!(error.contains("避免重复发送"));
        assert!(!error.contains("private"));
    }
}
