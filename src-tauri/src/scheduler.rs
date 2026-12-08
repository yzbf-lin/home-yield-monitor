use crate::config::{AppPaths, DEFAULT_SCHEDULE_TIME, TASK_NAME};
#[cfg(target_os = "windows")]
use crate::shortcuts::{ps_single_quote, run_powershell};
use regex::Regex;
use serde_json::{json, Value};
use std::fs;
use std::sync::LazyLock;

static RE_HHMM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([01]?\d|2[0-3]):([0-5]\d)$").unwrap());

fn validate_hhmm(time_str: &str) -> Result<String, String> {
    let trimmed = time_str.trim();
    let Some(caps) = RE_HHMM.captures(trimmed) else {
        return Err(format!("时间格式无效 '{time_str}'，请使用 HH:MM（如 09:30）"));
    };
    let h: u32 = caps[1].parse().unwrap_or(9);
    let m: u32 = caps[2].parse().unwrap_or(30);
    Ok(format!("{h:02}:{m:02}"))
}

#[cfg(target_os = "windows")]
fn run_ps(script: &str) -> Result<(bool, String, String), String> {
    let out = run_powershell(script).map_err(|e| format!("无法执行 PowerShell: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    Ok((out.status.success(), stdout, stderr))
}

pub fn install_windows_task(
    paths: &AppPaths,
    time_str: &str,
    include_logon_catchup: bool,
) -> Value {
    let hhmm = match validate_hhmm(time_str) {
        Ok(t) => t,
        Err(e) => return json!({"ok": false, "installed": false, "error": e}),
    };

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (paths, hhmm, include_logon_catchup);
        json!({"ok": false, "error": "Windows 计划任务仅支持 Windows 系统"})
    }

    #[cfg(target_os = "windows")]
    {
        let _ = fs::create_dir_all(&paths.log_dir);
        let exe = paths.preferred_launch_exe();
        let ps_exe = ps_single_quote(&exe.to_string_lossy());
        let ps_cwd = ps_single_quote(&paths.root_dir.to_string_lossy());
        let ps_task = ps_single_quote(TASK_NAME);

        let triggers_ps = if include_logon_catchup {
            format!(
                "$t1 = New-ScheduledTaskTrigger -Daily -At '{hhmm}'; $t2 = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME; $triggers = @($t1, $t2);"
            )
        } else {
            format!("$t1 = New-ScheduledTaskTrigger -Daily -At '{hhmm}'; $triggers = @($t1);")
        };

        let ps_cmd = format!(
            r#"
$ErrorActionPreference = 'Stop'
$action = New-ScheduledTaskAction -Execute {ps_exe} -Argument '--sync-silent' -WorkingDirectory {ps_cwd}
{triggers_ps}
$settings = New-ScheduledTaskSettingsSet `
    -StartWhenAvailable `
    -AllowStartIfOnBatteries `
    -DontStopIfGoingOnBatteries `
    -ExecutionTimeLimit (New-TimeSpan -Minutes 45) `
    -MultipleInstances IgnoreNew `
    -Hidden
$principal = New-ScheduledTaskPrincipal -UserId $env:USERNAME -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskName {ps_task} -Action $action -Trigger $triggers -Settings $settings -Principal $principal -Description 'Home Viewer (Native Rust) 每日无感采集小区租售比数据' -Force | Out-Null
Write-Output 'INSTALLED_OK'
"#
        );

        match run_ps(&ps_cmd) {
            Ok((true, stdout, _)) if stdout.contains("INSTALLED_OK") => {
                let mut status = get_windows_task_status(paths);
                if let Some(obj) = status.as_object_mut() {
                    obj.insert("ok".into(), json!(true));
                    obj.insert(
                        "message".into(),
                        json!(format!("已配置每日 {hhmm} 原生无感后台更新任务（零 Python，含休眠补跑）")),
                    );
                }
                status
            }
            Ok((_, stdout, stderr)) => json!({
                "ok": false,
                "installed": false,
                "task_name": TASK_NAME,
                "error": format!("{} {}", stderr.trim(), stdout.trim()).trim().to_string(),
            }),
            Err(e) => json!({
                "ok": false,
                "installed": false,
                "task_name": TASK_NAME,
                "error": e,
            }),
        }
    }
}

pub fn uninstall_windows_task() -> Value {
    #[cfg(not(target_os = "windows"))]
    {
        json!({"ok": false, "error": "仅支持 Windows"})
    }

    #[cfg(target_os = "windows")]
    {
        let ps_task = ps_single_quote(TASK_NAME);
        let script = format!(
            "Unregister-ScheduledTask -TaskName {ps_task} -Confirm:$false -ErrorAction SilentlyContinue; Write-Output 'DONE'"
        );
        let ok = run_ps(&script).map(|(s, _, _)| s).unwrap_or(false);
        json!({
            "ok": ok,
            "installed": false,
            "task_name": TASK_NAME,
            "message": format!("已移除计划任务 {TASK_NAME}"),
        })
    }
}

pub fn trigger_windows_task_now() -> Value {
    #[cfg(not(target_os = "windows"))]
    {
        json!({"ok": false, "error": "仅支持 Windows"})
    }

    #[cfg(target_os = "windows")]
    {
        let ps_task = ps_single_quote(TASK_NAME);
        let script = format!("Start-ScheduledTask -TaskName {ps_task}; Write-Output 'STARTED'");
        match run_ps(&script) {
            Ok((true, stdout, _)) if stdout.contains("STARTED") => json!({
                "ok": true,
                "message": "已在后台无感触发原生采集任务",
            }),
            Ok((_, stdout, stderr)) => json!({
                "ok": false,
                "message": format!("{} {}", stderr.trim(), stdout.trim()).trim().to_string(),
            }),
            Err(e) => json!({"ok": false, "message": e}),
        }
    }
}

pub fn get_windows_task_status(paths: &AppPaths) -> Value {
    let exe = paths.preferred_launch_exe();
    let log_path = paths.daily_log_path();
    let base = json!({
        "supported": cfg!(target_os = "windows"),
        "installed": false,
        "task_name": TASK_NAME,
        "state": "NotInstalled",
        "schedule_time": DEFAULT_SCHEDULE_TIME,
        "next_run_time": Value::Null,
        "last_run_time": Value::Null,
        "last_task_result": Value::Null,
        "runtime_mode": "Native Rust Binary (home-viewer.exe --sync-silent)",
        "exe_path": exe.to_string_lossy().to_string(),
        "log_path": log_path.to_string_lossy().to_string(),
    });

    #[cfg(not(target_os = "windows"))]
    {
        base
    }

    #[cfg(target_os = "windows")]
    {
        let mut base = base;
        let ps_task = ps_single_quote(TASK_NAME);
        let ps_cmd = format!(
            r#"
$t = Get-ScheduledTask -TaskName {ps_task} -ErrorAction SilentlyContinue
if (-not $t) {{
    @{{ installed = $false }} | ConvertTo-Json -Compress
    exit 0
}}
$info = Get-ScheduledTaskInfo -TaskName {ps_task} -ErrorAction SilentlyContinue
$dailyTime = ''
foreach ($tr in $t.Triggers) {{
    if ($tr.StartBoundary) {{
        $dailyTime = ([datetime]$tr.StartBoundary).ToString('HH:mm')
        break
    }}
}}
$actExe = if ($t.Actions.Count -gt 0) {{ [string]$t.Actions[0].Execute }} else {{ '' }}
$actArg = if ($t.Actions.Count -gt 0) {{ [string]$t.Actions[0].Arguments }} else {{ '' }}
@{{
    installed = $true
    state = [string]$t.State
    schedule_time = $dailyTime
    next_run_time = if ($info.NextRunTime -and $info.NextRunTime.Year -gt 2000) {{ $info.NextRunTime.ToString('yyyy-MM-dd HH:mm:ss') }} else {{ $null }}
    last_run_time = if ($info.LastRunTime -and $info.LastRunTime.Year -gt 2000) {{ $info.LastRunTime.ToString('yyyy-MM-dd HH:mm:ss') }} else {{ $null }}
    last_task_result = $info.LastTaskResult
    trigger_count = $t.Triggers.Count
    action_execute = $actExe
    action_arguments = $actArg
}} | ConvertTo-Json -Compress
"#
        );

        if let Ok((true, stdout, _)) = run_ps(&ps_cmd) {
            if let Some(json_line) = stdout
                .lines()
                .map(|l| l.trim())
                .rfind(|l| l.starts_with('{'))
            {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(json_line) {
                    if let Some(base_map) = base.as_object_mut() {
                        for (k, v) in map {
                            base_map.insert(k, v);
                        }
                    }
                }
            }
        }
        base
    }
}

pub(crate) fn manage_schedule_action(paths: &AppPaths, payload: &Value) -> Result<Value, String> {
    let action = payload
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("install");
    match action {
        "install" => Ok(install_windows_task(
            paths,
            payload
                .get("time")
                .and_then(|v| v.as_str())
                .unwrap_or(DEFAULT_SCHEDULE_TIME),
            payload
                .get("include_logon_catchup")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
        )),
        "uninstall" => Ok(uninstall_windows_task()),
        "run-now" => Ok(trigger_windows_task_now()),
        other => Err(format!("不支持的定时任务动作: {other}")),
    }
}

pub fn read_recent_logs(paths: &AppPaths, max_lines: usize) -> String {
    let log_path = paths.daily_log_path();
    let Ok(content) = fs::read_to_string(&log_path) else {
        return String::new();
    };
    let lines: Vec<&str> = content.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}
