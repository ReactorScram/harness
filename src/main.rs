use anyhow::Result;
use clap::Parser;
use ollama_rs::Ollama;
use ollama_rs::generation::{
    completion::request::GenerationRequest,
    parameters::{KeepAlive, ThinkType, TimeUnit},
};
use tokio::{
    io::{self, AsyncWriteExt},
    time::Instant,
};
use tokio_stream::StreamExt;

#[derive(Parser)]
#[command(name = "harness", about = "Ask LLMs about stuff")]
struct Cli {
    prompt: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    let ollama = Ollama::builder()
        .host("http://192.168.1.21")
        .port(11434)
        .build();

    let model = "qwen4:35b-a3b".to_string();

    let req = GenerationRequest::new(model, cli.prompt)
        .keep_alive(KeepAlive::Until {
            time: 12,
            unit: TimeUnit::Hours,
        })
        .think(ThinkType::Low);
    let mut stream = ollama.generate_stream(req).await.unwrap();

    let start_time = Instant::now();
    let mut thought_any_yet = false;
    let mut responded_yet = false;

    let mut stdout = io::stdout();
    while let Some(res) = stream.next().await {
        let responses = res.unwrap();
        for resp in responses {
            if !thought_any_yet && resp.thinking.is_some() {
                thought_any_yet = true;
                let ttft = start_time.elapsed();
                dbg!(ttft);
            }
            if !responded_yet && !resp.response.is_empty() {
                responded_yet = true;
                let ttfb = start_time.elapsed();
                dbg!(ttfb);
            }

            if let Some(thought) = &resp.thinking {
                stdout.write_all(thought.as_bytes()).await?;
                stdout.flush().await?;
            } else {
                stdout.write_all(resp.response.as_bytes()).await?;
                stdout.flush().await?;
            }
        }
    }

    Ok(())
}
