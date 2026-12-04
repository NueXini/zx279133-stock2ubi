//! Read-only partition backup service for the stock ZX279133 system.
//!
//! Serves a small Web page that lists the MTD partitions reported by the stock
//! kernel and streams any of them back as a file. Nothing is written to flash.

#[cfg(target_os = "linux")]
mod mtd;

#[cfg(target_os = "linux")]
mod linux_app {
    use zx279133_stock2ubi::display;

    use axum::body::Body;
    use axum::extract::Path;
    use axum::http::{HeaderValue, StatusCode, header};
    use axum::response::{Html, IntoResponse, Response};
    use axum::routing::get;
    use axum::{Json, Router};
    use serde::Serialize;
    use tokio::io::AsyncReadExt;
    use tokio_util::io::ReaderStream;

    use crate::mtd::{self, Partition};

    const INDEX_HTML: &str = include_str!("index.html");

    #[derive(Serialize)]
    struct ApiPartition {
        index: u32,
        name: String,
        size: u64,
        erase_size: u64,
        offset: Option<u64>,
    }

    impl ApiPartition {
        fn new(partition: &Partition) -> Self {
            Self {
                index: partition.index,
                name: partition.name.clone(),
                size: partition.size,
                erase_size: partition.erase_size,
                offset: partition.offset,
            }
        }
    }

    /// End of the highest partition whose physical offset is known.
    fn flash_size(partitions: &[Partition]) -> String {
        partitions
            .iter()
            .filter_map(|partition| partition.offset.map(|offset| offset + partition.size))
            .max()
            .map(display::format_size)
            .unwrap_or_else(|| "unknown".to_string())
    }

    fn html_escape(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    }

    fn partition_table(partitions: &[Partition]) -> String {
        if partitions.is_empty() {
            return "<p class=\"hint\" data-t=\"noPartitions\">No MTD partitions found.</p>"
                .to_string();
        }

        let mut html = String::from(
            "<table><thead><tr><th data-t=\"device\">Device</th><th data-t=\"name\">Name</th><th data-t=\"size\">Size</th><th data-t=\"eraseBlock\">Erase block</th><th data-t=\"physicalOffset\">Physical offset</th><th></th></tr></thead><tbody>",
        );
        for partition in partitions {
            let offset = partition
                .offset
                .map(|value| format!("0x{value:08x}"))
                .unwrap_or_else(|| "—".to_string());
            html.push_str(&format!(
                "<tr><td>mtd{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td><a data-t=\"download\" href=\"/backup/{}\">Download</a></td></tr>",
                partition.index,
                html_escape(&partition.name),
                display::format_size(partition.size),
                display::format_size(partition.erase_size),
                offset,
                partition.index,
            ));
        }
        html.push_str("</tbody></table>");
        html
    }

    fn no_store(response: &mut Response) {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }

    fn text_response(status: StatusCode, message: impl Into<String>) -> Response {
        let mut response = (status, message.into()).into_response();
        no_store(&mut response);
        response
    }

    async fn index() -> Response {
        let partitions = mtd::discover_partitions().unwrap_or_default();
        let page = INDEX_HTML
            .replace("{{VERSION}}", env!("CARGO_PKG_VERSION"))
            .replace("{{PARTITIONS}}", &partition_table(&partitions))
            .replace("{{FLASH_SIZE}}", &flash_size(&partitions));
        let mut response = Html(page).into_response();
        no_store(&mut response);
        response
    }

    async fn list_partitions() -> Response {
        match mtd::discover_partitions() {
            Ok(partitions) => {
                let body: Vec<ApiPartition> =
                    partitions.iter().map(ApiPartition::new).collect();
                let mut response = Json(body).into_response();
                no_store(&mut response);
                response
            }
            Err(error) => text_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Reading the MTD partition table failed: {error}"),
            ),
        }
    }

    fn backup_filename(partition: &Partition) -> String {
        format!("mtd{}-{}.bin", partition.index, partition.name)
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                    character
                } else {
                    '_'
                }
            })
            .collect()
    }

    async fn download_backup(Path(index): Path<u32>) -> Response {
        let partitions = match mtd::discover_partitions() {
            Ok(partitions) => partitions,
            Err(error) => {
                return text_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("Reading the MTD partition table failed: {error}"),
                );
            }
        };
        let Some(partition) = partitions
            .into_iter()
            .find(|partition| partition.index == index)
        else {
            return text_response(StatusCode::NOT_FOUND, "MTD partition not found");
        };

        let file = match tokio::fs::File::open(&partition.path).await {
            Ok(file) => file,
            Err(error) => {
                return text_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("Opening {} failed: {error}", partition.path.display()),
                );
            }
        };

        // The response length follows /proc/mtd; Tokio streams the raw device.
        let stream = ReaderStream::with_capacity(file.take(partition.size), 64 * 1024);
        let disposition = format!("attachment; filename=\"{}\"", backup_filename(&partition));
        let mut response = Response::new(Body::from_stream(stream));
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        response.headers_mut().insert(
            header::CONTENT_LENGTH,
            HeaderValue::from_str(&partition.size.to_string()).unwrap(),
        );
        response.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_str(&disposition).unwrap(),
        );
        no_store(&mut response);
        response
    }

    fn parse_arguments() -> Result<String, String> {
        let mut listen = "0.0.0.0:3333".to_string();
        let mut arguments = std::env::args().skip(1);
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--listen" => {
                    listen = arguments
                        .next()
                        .ok_or_else(|| "--listen requires an address".to_string())?;
                }
                "--help" | "-h" => {
                    println!("usage: zx279133-stock2ubi [--listen 0.0.0.0:3333]");
                    println!();
                    println!("Read-only MTD partition backup for the stock ZX279133 system.");
                    std::process::exit(0);
                }
                _ => return Err(format!("Unknown argument: {argument}")),
            }
        }
        Ok(listen)
    }

    pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
        let listen = parse_arguments()?;
        if unsafe { libc::geteuid() } != 0 {
            eprintln!("Reading /dev/mtd* requires root privileges");
        }
        match mtd::discover_partitions() {
            Ok(partitions) => println!("Found {} MTD partitions", partitions.len()),
            Err(error) => eprintln!("Reading /proc/mtd failed: {error}"),
        }
        let app = Router::new()
            .route("/", get(index))
            .route("/backup/{index}", get(download_backup))
            .route("/api/partitions", get(list_partitions));
        let listener = tokio::net::TcpListener::bind(&listen).await?;
        println!("ZX279133 Stock2UBI backup listening on http://{listen}");
        axum::serve(listener, app).await?;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    linux_app::run().await
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("zx279133-stock2ubi requires Linux MTD character devices");
}
