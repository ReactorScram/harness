```
[src/ollama_api.rs:85:9] serde_json::to_string(&req)?.len() = 2242

[src/ollama_api.rs:27:17] start_time.elapsed() = 18.037383622s
[src/app.rs:110:13] final_data = ChatMessageFinalResponseData {
    total_duration: 18394372000,
    load_duration: 14817500,
    prompt_eval_count: 727,
    prompt_eval_cached_count: Some(
        0,
    ),
    prompt_eval_duration: 15102399000,
    eval_count: 28,
    eval_duration: 3172990000,
}

[src/ollama_api.rs:85:9] serde_json::to_string(&req)?.len() = 2549
Tool call: fetch {"url":"reference/README.md"}
[src/ollama_api.rs:27:17] start_time.elapsed() = 4.284078659s
[src/app.rs:110:13] final_data = ChatMessageFinalResponseData {
    total_duration: 4623549900,
    load_duration: 12368100,
    prompt_eval_count: 772,
    prompt_eval_cached_count: Some(
        754,
    ),
    prompt_eval_duration: 1023504000,
    eval_count: 25,
    eval_duration: 3575963000,
}

[src/ollama_api.rs:85:9] serde_json::to_string(&req)?.len() = 2840
Tool call: ls {"path":"reference"}
[src/ollama_api.rs:27:17] start_time.elapsed() = 6.699536688s
[src/app.rs:110:13] final_data = ChatMessageFinalResponseData {
    total_duration: 7019364400,
    load_duration: 23552300,
    prompt_eval_count: 816,
    prompt_eval_cached_count: Some(
        796,
    ),
    prompt_eval_duration: 871418000,
    eval_count: 53,
    eval_duration: 6116961000,
}

[src/ollama_api.rs:85:9] serde_json::to_string(&req)?.len() = 3471
Tool call: read_lines {"path":"reference/README.md","start_line":1,"count":100}
[src/ollama_api.rs:27:17] start_time.elapsed() = 9.495877524s
[src/app.rs:110:13] final_data = ChatMessageFinalResponseData {
    total_duration: 9827970200,
    load_duration: 9693600,
    prompt_eval_count: 969,
    prompt_eval_cached_count: Some(
        868,
    ),
    prompt_eval_duration: 3411040000,
    eval_count: 55,
    eval_duration: 6397245000,
}


[src/ollama_api.rs:85:9] serde_json::to_string(&req)?.len() = 4336
Tool call: read_lines {"path":"reference/cargo-crap.md","start_line":1,"count":100}
[src/ollama_api.rs:27:17] start_time.elapsed() = 4.592031784s
I'll help you create a patch for CLI arguments to disable edit tools by default. Let me first explore the project structure to understand how CLI arguments are currently handled.[src/app.rs:110:13] final_data = ChatMessageFinalResponseData {
    total_duration: 11693587000,
    load_duration: 10596100,
    prompt_eval_count: 1164,
    prompt_eval_cached_count: Some(
        1023,
    ),
    prompt_eval_duration: 4570098000,
    eval_count: 58,
    eval_duration: 7103572000,
}

[src/ollama_api.rs:85:9] serde_json::to_string(&req)?.len() = 4884
Tool call: ls {"path":"."}
[src/ollama_api.rs:27:17] start_time.elapsed() = 4.439802887s
[src/app.rs:110:13] final_data = ChatMessageFinalResponseData {
    total_duration: 4776732000,
    load_duration: 8434700,
    prompt_eval_count: 1263,
    prompt_eval_cached_count: Some(
        1221,
    ),
    prompt_eval_duration: 1621209000,
    eval_count: 25,
    eval_duration: 3132331000,
}

[src/ollama_api.rs:85:9] serde_json::to_string(&req)?.len() = 5195
Tool call: ls {"path":"src"}
[src/ollama_api.rs:27:17] start_time.elapsed() = 7.16218038s
[src/app.rs:110:13] final_data = ChatMessageFinalResponseData {
    total_duration: 7506117300,
    load_duration: 9107300,
    prompt_eval_count: 1316,
    prompt_eval_cached_count: Some(
        1287,
    ),
    prompt_eval_duration: 1241826000,
    eval_count: 52,
    eval_duration: 6246843000,
}
```
