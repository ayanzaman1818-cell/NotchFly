"""Tool risk classification (`safe` | `confirm` | `block`) for Workstream D — Permission Gate.

Every registered tool has an explicit default risk tier. Desktop input tools
(`desktop_click`, `desktop_type`, `desktop_hotkey`) and generic external actions
(`composio_execute_action`) also evaluate live/argument context (target window
title/process or action verb) against a configurable sensitive-context list.
"""

from __future__ import annotations

import json
import os
import re
from dataclasses import dataclass
from typing import Any, Literal

RiskLevel = Literal["safe", "confirm", "block"]

# Configurable sensitive window / process keywords (override or extend via JARVIS_SENSITIVE_WINDOWS env)
DEFAULT_SENSITIVE_WINDOW_PATTERNS: tuple[str, ...] = (
    "checkout",
    "payment",
    "billing",
    "order review",
    "place order",
    "cart",
    "stripe",
    "paypal",
    "bank",
    "banking",
    "chase",
    "wellsfargo",
    "citibank",
    "compose",
    "new message",
    "gmail",
    "outlook",
    "mail",
    "thunderbird",
    "settings",
    "control panel",
    "system configuration",
    "registry editor",
    "regedit",
    "task manager",
    "credential",
    "password",
    "1password",
    "bitwarden",
    "keepass",
    "sign in",
    "log in",
    "github",
    "notion",
    "delete",
    "confirm",
)

# Extra-high-risk contexts where typing secrets/credentials is strictly blocked
DEFAULT_BLOCK_TYPE_PATTERNS: tuple[str, ...] = (
    "enter password",
    "credit card",
    "card number",
    "cvv",
    "bank login",
    "wire transfer",
    "1password",
    "bitwarden",
    "keepass",
)

# Composio read-only action tokens (everything else mutates external state -> confirm)
_COMPOSIO_READ_RE = re.compile(
    r"(?:^|_)(GET|LIST|FETCH|SEARCH|FIND|READ|QUERY|RETRIEVE|VIEW|DESCRIBE|STATUS|CHECK)(?:_|$)",
    re.IGNORECASE,
)

# Explicit default risk level for every one of the 99 registered tools
TOOL_RISK_LEVELS: dict[str, RiskLevel] = {
    # --- Always CONFIRM: external messages, emails, calendar writes, Drive writes, calls ---
    "gmail_prepare_email": "confirm",
    "calendar_prepare_event": "confirm",
    "drive_create_text_prepare": "confirm",
    "confirm_action": "confirm",
    "call_me": "confirm",
    "pc_send_file": "confirm",
    # --- Always CONFIRM: deletions, overwrites, downloads, destructive PC / power / process control ---
    "delete_note": "confirm",
    "delete_expense": "confirm",
    "cancel_reminder": "confirm",
    "cancel_price_watch": "confirm",
    "pc_kill_process": "confirm",
    "pc_power_control": "confirm",
    "pc_lock": "confirm",
    "pc_organize_downloads": "confirm",
    "pc_download_url": "confirm",
    "export_data": "confirm",
    # --- Always CONFIRM by default unless clearly read-only (refined in classify_tool_risk) ---
    "composio_execute_action": "confirm",
    "composio_connect_app": "confirm",
    # --- Context-sensitive desktop GUI input (safe normally, escalated to confirm/block on sensitive windows) ---
    "desktop_click": "safe",
    "desktop_type": "safe",
    "desktop_hotkey": "safe",
    # --- Browser actions (safe normally, browser_click/browser_type escalated on sensitive inputs/pages) ---
    "browser_click": "safe",
    "browser_type": "safe",
    # --- Explicitly SAFE read-only / local utility tools ---
    "add_task": "safe",
    "archive_article": "safe",
    "browser_back": "safe",
    "browser_open": "safe",
    "browser_screenshot": "safe",
    "browser_scroll": "safe",
    "budget_report": "safe",
    "calendar_search": "safe",
    "calendar_today": "safe",
    "check_price_watches": "safe",
    "complete_task": "safe",
    "composio_list_connections": "safe",
    "deep_research": "safe",
    "desktop_focus_window": "safe",
    "desktop_list_windows": "safe",
    "desktop_scroll": "safe",
    "desktop_ui_tree": "safe",
    "drive_search": "safe",
    "enroll_study_topic": "safe",
    "expense_chart": "safe",
    "expense_report": "safe",
    "forget_learned_item": "confirm",
    "forget_memory": "confirm",
    "get_weather": "safe",
    "gmail_read": "safe",
    "gmail_search": "safe",
    "habit_chart": "safe",
    "habit_report": "safe",
    "jarvis_voice_clip": "safe",
    "list_agent_jobs": "safe",
    "list_learned_knowledge": "safe",
    "list_memories": "safe",
    "list_notes": "safe",
    "list_price_watches": "safe",
    "list_reminders": "safe",
    "list_study_curriculum": "safe",
    "list_tasks": "safe",
    "log_expense": "safe",
    "log_habit": "safe",
    "pc_clipboard_get": "safe",
    "pc_clipboard_set": "safe",
    "pc_focus_mode": "safe",
    "pc_inspect_window": "safe",
    "pc_launch_app": "safe",
    "pc_list_files": "safe",
    "pc_list_windows": "safe",
    "pc_media_control": "safe",
    "pc_network_info": "safe",
    "pc_notify": "safe",
    "pc_run_diagnostic": "safe",
    "pc_screenshot": "safe",
    "pc_speak_aloud": "safe",
    "pc_status": "safe",
    "pc_stay_awake": "safe",
    "pc_top_processes": "safe",
    "pc_window_control": "safe",
    "plan_goal": "safe",
    "price_lookup": "safe",
    "quiz_from_study_notes": "safe",
    "read_page": "safe",
    "remember": "safe",
    "save_note": "safe",
    "schedule_agent_job": "confirm",
    "search_knowledge": "safe",
    "see_screen": "safe",
    "set_budget": "safe",
    "set_preference": "safe",
    "set_reminder": "safe",
    "set_reminder_at": "safe",
    "set_voice_chat_mode": "safe",
    "speak": "safe",
    "spotify_play": "safe",
    "spotify_status": "safe",
    "start_focus_timer": "safe",
    "study_next_lesson": "safe",
    "tech_news": "safe",
    "watch_price": "safe",
    "web_search": "safe",
    "youtube_transcript": "safe",
}


@dataclass(frozen=True)
class ToolRiskDecision:
    level: RiskLevel
    reason: str
    title: str
    human_summary: str
    details: str


def configured_sensitive_patterns() -> tuple[str, ...]:
    """Return default sensitive window/process patterns plus any comma-separated user overrides."""
    extra_raw = os.environ.get("JARVIS_SENSITIVE_WINDOWS", "").strip()
    if not extra_raw:
        return DEFAULT_SENSITIVE_WINDOW_PATTERNS
    extras = tuple(p.strip().lower() for p in extra_raw.split(",") if p.strip())
    return DEFAULT_SENSITIVE_WINDOW_PATTERNS + extras


def configured_blocked_tools() -> set[str]:
    raw = os.environ.get("JARVIS_BLOCKED_TOOLS", "").strip()
    if not raw:
        return set()
    return {t.strip() for t in raw.split(",") if t.strip()}


def get_active_window_context() -> tuple[str, str]:
    """Return `(window_title, process_name)` for the current Win32 foreground window."""
    if os.name != "nt":
        return "", ""
    try:
        import ctypes
        from ctypes import wintypes

        user32 = ctypes.windll.user32
        kernel32 = ctypes.windll.kernel32
        hwnd = user32.GetForegroundWindow()
        if not hwnd:
            return "", ""

        length = user32.GetWindowTextLengthW(hwnd)
        title = ""
        if length > 0:
            buf = ctypes.create_unicode_buffer(min(length + 1, 512))
            user32.GetWindowTextW(hwnd, buf, len(buf))
            title = buf.value

        pid = wintypes.DWORD(0)
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        proc_name = ""
        if pid.value:
            PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
            hproc = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid.value)
            if hproc:
                try:
                    size = wintypes.DWORD(512)
                    pbuf = ctypes.create_unicode_buffer(512)
                    if kernel32.QueryFullProcessImageNameW(hproc, 0, pbuf, ctypes.byref(size)):
                        proc_name = os.path.basename(pbuf.value)
                finally:
                    kernel32.CloseHandle(hproc)
        return title, proc_name
    except Exception:
        return "", ""


def _format_details(name: str, args: dict[str, Any], target_ctx: str = "") -> str:
    try:
        args_str = json.dumps(args, ensure_ascii=False, sort_keys=True)
    except Exception:
        args_str = str(args)
    if len(args_str) > 220:
        args_str = args_str[:219] + "…"
    parts = [f"Tool: {name}"]
    if target_ctx:
        parts.append(f"Window: {target_ctx[:80]}")
    if args:
        parts.append(f"Args: {args_str}")
    return " · ".join(parts)


def _human_summary(name: str, args: dict[str, Any], target_ctx: str = "") -> tuple[str, str]:
    """Return `(short_title, human_summary)` tailored for the Permission Gate card."""
    if name == "gmail_prepare_email":
        to = str(args.get("to") or args.get("recipient") or "recipient").strip()
        subj = str(args.get("subject") or "(no subject)").strip()
        return "Send Email", f"Send email to {to} — Subject: {subj[:60]}"
    if name == "calendar_prepare_event":
        summary = str(args.get("summary") or args.get("title") or "event").strip()
        when = str(args.get("start") or args.get("start_time") or "").strip()
        suffix = f" ({when})" if when else ""
        return "Calendar Event", f"Create calendar event “{summary[:55]}”{suffix}"
    if name == "drive_create_text_prepare":
        fname = str(args.get("name") or args.get("title") or "document").strip()
        return "Create Drive File", f"Create Google Drive file “{fname[:60]}”"
    if name == "confirm_action":
        tok = str(args.get("token") or "").strip()
        return "Confirm Action", f"Execute pending protected action ({tok[:16] or 'token'})"
    if name == "composio_execute_action":
        act = str(args.get("action") or args.get("action_name") or "external action").strip()
        return "External App Action", f"Run external action {act[:65]}"
    if name == "composio_connect_app":
        app = str(args.get("app") or args.get("toolkit") or "app").strip()
        return "Connect App", f"Open OAuth link to connect {app}"
    if name == "pc_kill_process":
        proc = str(args.get("name") or args.get("process") or args.get("pid") or "process").strip()
        return "Stop Process", f"Terminate running process “{proc[:50]}”"
    if name == "pc_power_control":
        act = str(args.get("action") or "power change").strip()
        return "PC Power Action", f"Execute PC power command: {act}"
    if name == "pc_lock":
        return "Lock PC", "Lock this Windows workstation immediately"
    if name == "pc_send_file":
        path = str(args.get("path") or args.get("filename") or "file").strip()
        return "Send PC File", f"Send local file “{os.path.basename(path)[:55]}”"
    if name == "pc_download_url":
        url = str(args.get("url") or "URL").strip()
        return "Download File", f"Download file to PC from {url[:60]}"
    if name == "pc_organize_downloads":
        return "Organize Downloads", "Move and reorganize files in your Downloads folder"
    if name == "delete_note":
        nid = str(args.get("note_id") or args.get("title") or "").strip()
        return "Delete Note", f"Permanently delete note {nid[:50]}"
    if name == "delete_expense":
        eid = str(args.get("expense_id") or "").strip()
        return "Delete Expense", f"Delete expense entry #{eid}"
    if name == "call_me":
        msg = str(args.get("message") or args.get("reason") or "voice call").strip()
        return "Place Phone Call", f"Place an outbound call: {msg[:60]}"
    if name == "schedule_agent_job":
        task = str(args.get("prompt") or args.get("task") or "scheduled job").strip()
        return "Schedule Standing Order", f"Schedule autonomous background job: {task[:55]}"
    if name in ("desktop_click", "desktop_type", "desktop_hotkey"):
        verb = {"desktop_click": "Click", "desktop_type": "Type text", "desktop_hotkey": "Press hotkey"}[name]
        ctx_lbl = target_ctx[:50] if target_ctx else "sensitive window"
        return "Protected Desktop Action", f"{verb} inside “{ctx_lbl}”"
    if name in ("browser_click", "browser_type"):
        verb = "Click" if name == "browser_click" else "Type"
        target = str(args.get("selector") or args.get("text") or "element").strip()
        return "Protected Browser Action", f"{verb} on sensitive browser element “{target[:50]}”"
    return "Permission Required", f"Allow JARVIS to run {name.replace('_', ' ')}?"


def classify_tool_risk(
    name: str,
    args: dict[str, Any] | None = None,
    *,
    active_window: tuple[str, str] | None = None,
    sensitive_patterns: tuple[str, ...] | None = None,
) -> ToolRiskDecision:
    """Classify a tool invocation into `safe`, `confirm`, or `block` with human-readable details."""
    a = args or {}
    if name in configured_blocked_tools():
        title, summary = _human_summary(name, a)
        return ToolRiskDecision(
            level="block",
            reason=f"Tool '{name}' is explicitly blocked by policy.",
            title=title,
            human_summary=summary,
            details=_format_details(name, a),
        )

    patterns = sensitive_patterns if sensitive_patterns is not None else configured_sensitive_patterns()

    # 1. Context-sensitive desktop GUI input
    if name in ("desktop_click", "desktop_type", "desktop_hotkey"):
        arg_win = str(a.get("window_title") or "").strip()
        if active_window is not None:
            fg_title, fg_proc = active_window
        else:
            fg_title, fg_proc = get_active_window_context()
        target_ctx = arg_win or " · ".join(p for p in (fg_title, fg_proc) if p)
        hay = f"{arg_win} {fg_title} {fg_proc}".lower()

        if name == "desktop_type" and any(pat in hay for pat in DEFAULT_BLOCK_TYPE_PATTERNS):
            title, summary = _human_summary(name, a, target_ctx)
            return ToolRiskDecision(
                level="block",
                reason=f"Typing into credential/payment window '{target_ctx}' is blocked.",
                title="Blocked Credential Entry",
                human_summary=summary,
                details=_format_details(name, a, target_ctx),
            )

        matched = next((pat for pat in patterns if pat in hay), None)
        if matched:
            title, summary = _human_summary(name, a, target_ctx)
            return ToolRiskDecision(
                level="confirm",
                reason=f"Target window matches sensitive context '{matched}'.",
                title=title,
                human_summary=summary,
                details=_format_details(name, a, target_ctx),
            )

        return ToolRiskDecision(
            level="safe",
            reason="Non-sensitive desktop context.",
            title=name,
            human_summary=f"Run {name}",
            details=_format_details(name, a, target_ctx),
        )

    # 2. Browser click/type escalation on sensitive targets (checkout/send/delete/password/pay)
    if name in ("browser_click", "browser_type"):
        hay = " ".join(str(v) for v in a.values()).lower()
        matched = next((pat for pat in patterns if pat in hay), None)
        if matched:
            title, summary = _human_summary(name, a)
            return ToolRiskDecision(
                level="confirm",
                reason=f"Browser interaction matches sensitive keyword '{matched}'.",
                title=title,
                human_summary=summary,
                details=_format_details(name, a),
            )
        return ToolRiskDecision(
            level="safe",
            reason="Standard browser interaction.",
            title=name,
            human_summary=f"Run {name}",
            details=_format_details(name, a),
        )

    # 3. Composio actions: read-only actions are safe; mutating actions require confirm
    if name == "composio_execute_action":
        act_name = str(a.get("action") or a.get("action_name") or "").strip()
        if act_name and _COMPOSIO_READ_RE.search(act_name) and not re.search(
            r"(SEND|CREATE|DELETE|REMOVE|UPDATE|PATCH|POST|PUT|MODIFY|TRASH|PURCHASE|PAY)",
            act_name,
            re.IGNORECASE,
        ):
            return ToolRiskDecision(
                level="safe",
                reason=f"Read-only Composio action '{act_name}'.",
                title=name,
                human_summary=f"Run {act_name}",
                details=_format_details(name, a),
            )
        title, summary = _human_summary(name, a)
        return ToolRiskDecision(
            level="confirm",
            reason=f"External mutating Composio action '{act_name or 'unknown'}'.",
            title=title,
            human_summary=summary,
            details=_format_details(name, a),
        )

    # 4. Default table lookup (unknown tools conservatively require confirm)
    level: RiskLevel = TOOL_RISK_LEVELS.get(name, "confirm")
    title, summary = _human_summary(name, a)
    reason = (
        f"Tool '{name}' is tagged '{level}'."
        if name in TOOL_RISK_LEVELS
        else f"Unclassified tool '{name}' defaults to confirm."
    )
    return ToolRiskDecision(
        level=level,
        reason=reason,
        title=title,
        human_summary=summary,
        details=_format_details(name, a),
    )
