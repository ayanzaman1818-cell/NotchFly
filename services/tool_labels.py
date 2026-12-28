"""Human-friendly labels and icon kinds for every registered JARVIS tool (Workstream C)."""

from __future__ import annotations

from typing import Any

# Maps tool name -> (short active label, icon tag)
TOOL_LABELS: dict[str, tuple[str, str]] = {
    # Desktop computer-use & screen vision
    "see_screen": ("Looking at screen…", "eye"),
    "desktop_ui_tree": ("Reading screen UI…", "eye"),
    "pc_screenshot": ("Capturing screen…", "eye"),
    "pc_inspect_window": ("Inspecting window…", "eye"),
    "desktop_click": ("Clicking on screen…", "cursor"),
    "desktop_type": ("Typing text…", "keyboard"),
    "desktop_hotkey": ("Pressing shortcut…", "keyboard"),
    "desktop_scroll": ("Scrolling window…", "cursor"),
    "desktop_focus_window": ("Focusing window…", "window"),
    "desktop_list_windows": ("Listing windows…", "window"),
    "pc_list_windows": ("Listing windows…", "window"),
    "pc_window_control": ("Adjusting window…", "window"),
    "pc_launch_app": ("Launching app…", "app"),
    "pc_kill_process": ("Stopping process…", "cpu"),
    "pc_top_processes": ("Checking processes…", "cpu"),
    "pc_status": ("Checking PC status…", "cpu"),
    "pc_run_diagnostic": ("Running diagnostics…", "cpu"),
    "pc_network_info": ("Checking network…", "wifi"),
    "pc_clipboard_get": ("Reading clipboard…", "clipboard"),
    "pc_clipboard_set": ("Copying to clipboard…", "clipboard"),
    "pc_list_files": ("Listing PC files…", "folder"),
    "pc_send_file": ("Sending file…", "folder"),
    "pc_download_url": ("Downloading file…", "download"),
    "pc_organize_downloads": ("Organizing Downloads…", "folder"),
    "pc_focus_mode": ("Toggling Focus Mode…", "focus"),
    "pc_lock": ("Locking PC…", "lock"),
    "pc_power_control": ("Controlling power…", "power"),
    "pc_stay_awake": ("Toggling Keep-Awake…", "power"),
    "pc_notify": ("Sending notification…", "bell"),
    "pc_speak_aloud": ("Speaking aloud…", "voice"),
    "pc_media_control": ("Controlling media…", "music"),
    # Spotify
    "spotify_play": ("Opening Spotify…", "music"),
    "spotify_status": ("Checking Spotify…", "music"),
    # Browser & Web Research
    "browser_open": ("Opening webpage…", "globe"),
    "browser_click": ("Clicking webpage…", "cursor"),
    "browser_type": ("Typing in browser…", "keyboard"),
    "browser_scroll": ("Scrolling page…", "globe"),
    "browser_back": ("Going back…", "globe"),
    "browser_screenshot": ("Viewing browser…", "eye"),
    "web_search": ("Searching the web…", "search"),
    "read_page": ("Reading webpage…", "globe"),
    "deep_research": ("Running deep research…", "search"),
    "price_lookup": ("Checking prices…", "search"),
    "youtube_transcript": ("Reading transcript…", "video"),
    "tech_news": ("Checking tech news…", "news"),
    "get_weather": ("Checking weather…", "weather"),
    # Gmail, Calendar, Drive, Composio
    "gmail_search": ("Checking Gmail…", "mail"),
    "gmail_read": ("Reading email…", "mail"),
    "gmail_prepare_email": ("Drafting email…", "mail"),
    "calendar_today": ("Checking calendar…", "calendar"),
    "calendar_search": ("Searching calendar…", "calendar"),
    "calendar_prepare_event": ("Drafting event…", "calendar"),
    "drive_search": ("Searching Drive…", "folder"),
    "drive_create_text_prepare": ("Drafting Drive file…", "folder"),
    "composio_list_connections": ("Checking connected apps…", "plug"),
    "composio_connect_app": ("Connecting app…", "plug"),
    "composio_execute_action": ("Running app action…", "plug"),
    "confirm_action": ("Confirming action…", "shield"),
    # Tasks, Reminders, Focus, Goals, Standing Orders
    "add_task": ("Adding task…", "check"),
    "list_tasks": ("Checking tasks…", "check"),
    "complete_task": ("Completing task…", "check"),
    "set_reminder": ("Setting reminder…", "bell"),
    "set_reminder_at": ("Scheduling reminder…", "bell"),
    "list_reminders": ("Checking reminders…", "bell"),
    "cancel_reminder": ("Cancelling reminder…", "bell"),
    "start_focus_timer": ("Starting focus timer…", "timer"),
    "plan_goal": ("Planning goal…", "spark"),
    "schedule_agent_job": ("Scheduling agent job…", "timer"),
    "list_agent_jobs": ("Checking agent jobs…", "timer"),
    # Memory, Knowledge Vault & Study Mode
    "remember": ("Saving to memory…", "brain"),
    "list_memories": ("Checking memory…", "brain"),
    "list_learned_knowledge": ("Checking learned memory…", "brain"),
    "forget_memory": ("Updating memory…", "brain"),
    "forget_learned_item": ("Updating learned memory…", "brain"),
    "set_preference": ("Saving preference…", "settings"),
    "save_note": ("Saving note…", "note"),
    "list_notes": ("Checking notes…", "note"),
    "delete_note": ("Deleting note…", "note"),
    "archive_article": ("Archiving article…", "note"),
    "search_knowledge": ("Searching notes…", "search"),
    "enroll_study_topic": ("Enrolling study topic…", "book"),
    "study_next_lesson": ("Studying next lesson…", "book"),
    "list_study_curriculum": ("Checking syllabus…", "book"),
    "quiz_from_study_notes": ("Preparing quiz…", "book"),
    # Finance, Habits & Price Watchdogs
    "log_expense": ("Logging expense…", "chart"),
    "delete_expense": ("Deleting expense…", "chart"),
    "expense_report": ("Building expense report…", "chart"),
    "expense_chart": ("Charting expenses…", "chart"),
    "set_budget": ("Updating budget…", "chart"),
    "budget_report": ("Checking budget…", "chart"),
    "log_habit": ("Logging habit…", "check"),
    "habit_report": ("Checking habits…", "chart"),
    "habit_chart": ("Charting habits…", "chart"),
    "export_data": ("Exporting data…", "download"),
    "watch_price": ("Adding price watch…", "tag"),
    "list_price_watches": ("Checking price watches…", "tag"),
    "check_price_watches": ("Scanning prices…", "tag"),
    "cancel_price_watch": ("Removing price watch…", "tag"),
    # Voice & Calls
    "speak": ("Generating voice…", "voice"),
    "jarvis_voice_clip": ("Creating voice clip…", "voice"),
    "set_voice_chat_mode": ("Updating voice mode…", "voice"),
    "call_me": ("Placing call…", "phone"),
}


def tool_label_and_icon(name: str, args: dict[str, Any] | None = None) -> tuple[str, str]:
    """Return a concise human-friendly status label and icon tag for any tool call."""
    base_label, icon = TOOL_LABELS.get(name, (f"Running {name.replace('_', ' ')}…", "spark"))
    if not args:
        return base_label, icon

    # Enrich select high-frequency tools with compact context (kept <= 28 chars)
    if name == "pc_launch_app":
        app = str(args.get("app") or args.get("name") or "").strip()
        if app:
            return f"Opening {app[:16]}…", icon
    elif name == "spotify_play":
        q = str(args.get("query") or "").strip()
        if q:
            return f"Playing {q[:16]}…", icon
    elif name == "composio_execute_action":
        action = str(args.get("action") or "").strip().lower()
        if "gmail" in action:
            return "Running Gmail action…", "mail"
        if "calendar" in action:
            return "Updating Calendar…", "calendar"
        if "github" in action:
            return "Running GitHub action…", "plug"
        if "notion" in action:
            return "Updating Notion…", "note"
    elif name == "desktop_click":
        target = str(args.get("target") or args.get("label") or "").strip()
        if target:
            return f"Clicking {target[:15]}…", icon

    return base_label, icon


def short_tool_summary(result: Any, max_len: int = 96) -> str:
    """Compact single-line summary of a tool result for SSE step_finished events."""
    txt = str(result or "").strip().splitlines()
    first = txt[0].strip() if txt else "Done"
    if len(first) > max_len:
        return first[: max_len - 1] + "…"
    return first or "Done"
