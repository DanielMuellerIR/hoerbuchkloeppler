import http from "node:http";
import {readFile} from "node:fs/promises";

export async function previewServer(port = 8080) {
  const ui = new URL("../", import.meta.url);
  const routes = new Map([
    ["/", ["index.html", "text/html"]], ["/style.css", ["style.css", "text/css"]],
    ["/caption.css", ["caption.css", "text/css"]],
    ...["caption", "app", "host", "dom", "dialogs"].map(name => [`/${name}.js`, [`${name}.js`, "text/javascript"]]),
    ["/fonts/Geist.woff2", ["fonts/Geist.woff2", "font/woff2"]],
    ["/app-icon.png", ["app-icon.png", "image/png"]],
    ["/mock.js", ["dev/mock.js", "text/javascript"]],
  ]);
  const server = http.createServer(async (request, response) => {
    const route = routes.get(new URL(request.url, "http://localhost").pathname);
    if (!route) { response.writeHead(404).end(); return; }
    try {
      const [path, type] = route;
      let content = await readFile(new URL(path, ui));
      if (path === "index.html") {
        content = content.toString("utf8").replace('<html lang="de">', '<html lang="de" data-preview>')
          .replace('src="app.js"', 'src="mock.js"');
      }
      const contentType = type.startsWith("text/") ? `${type}; charset=utf-8` : type;
      response.writeHead(200, {"Content-Type": contentType}).end(content);
    } catch (error) {
      response.writeHead(500).end(error.message);
    }
  });
  return new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, "127.0.0.1", () => resolve(server));
  });
}

if (process.argv[1] && new URL(import.meta.url).pathname === process.argv[1]) {
  const server = await previewServer(Number(process.argv[2] ?? 8080));
  process.stdout.write(`Lokales Oberflächenmuster: http://127.0.0.1:${server.address().port}/\n`);
}
