use axum::response::Html;

pub fn render(server_name: &str, version: &str) -> Html<String> {
    // Deliberately tiny: no counts, no user data, no JavaScript.
    let name = html_escape(server_name);
    Html(format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{name}</title>
<style>
:root {{ color-scheme: dark light }}
body {{ font: 16px/1.5 system-ui, sans-serif; margin: 0; display: grid;
       place-items: center; min-height: 100vh; background: #101114; color: #e8e8ea }}
main {{ text-align: center; padding: 2rem }}
h1 {{ font-size: 1.6rem; margin: 0 0 .4rem }}
p {{ margin: .2rem 0; color: #9aa0a6 }}
code {{ color: #7ee787 }}
</style>
</head>
<body>
<main>
<h1>{name}</h1>
<p>Sonzeer music server is running.</p>
<p>API: <code>/api/v1</code> · <a href="/health/ready" style="color:#7ee787">health</a></p>
<p>v{version}</p>
</main>
</body>
</html>"#
    ))
}

fn html_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
