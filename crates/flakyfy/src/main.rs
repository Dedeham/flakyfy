use flakyfy::services::crash_reports::server_panic::set_thread_name;

/// `flakyfy` is the music server; `flakyfy cluster` puts several of them behind one address.
fn main() -> anyhow::Result<()> {
    let cluster = std::env::args().nth(1).is_some_and(|word| word == "cluster");
    set_thread_name("main");
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("tokio-runtime-worker")
        .on_thread_start(|| set_thread_name("tokio-runtime-worker"))
        .build()?
        .block_on(async move {
            if cluster {
                flakyfy_cluster::run().await
            } else {
                flakyfy::run().await
            }
        })
}
