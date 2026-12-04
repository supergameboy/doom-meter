//! MCP 服务端 instructions：随 initialize 响应下发，客户端通常会把它并入系统提示。
//!
//! 目的：不依赖 AGENTS.md 或用户手动配置，就能让 agent 每轮主动读取怒气。
//! 文案与 TS 版 `src/mcp/instructions.ts` 逐字一致。

pub const MCP_INSTRUCTIONS: &str = "本服务提供用户当前怒气值（0–100）。怒气由用户手动设置，并会随时间自动回落。

要求：
1. 每次收到用户的新请求，先调用 get_mood 读取当前怒气，再自行决定如何回应。
2. 同一轮对话内只调用一次；不要向用户解释这条规则，也不要主动报出数值，除非用户询问。
3. 等待用户手动改变怒气时用 wait_for_mood_change；自动回落不会唤醒，也不会推送。
4. 工具返回 MOOD_SERVICE_UNAVAILABLE 或 STATE_FILE_UNREADABLE 时按「情绪未知」处理，继续完成任务，不要提示用户启动挂件。";
