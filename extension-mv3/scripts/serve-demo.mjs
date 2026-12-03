import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const demoHtmlPath = path.resolve(__dirname, "../demo/index.html");
const port = Number(process.env.PORT || 4173);

const server = http.createServer((req, res) => {
  const urlPath = (req.url || "/").split("?")[0];
  if (urlPath === "/favicon.ico") {
    res.writeHead(204);
    res.end();
    return;
  }

  const html = fs.readFileSync(demoHtmlPath, "utf8");
  res.writeHead(200, {
    "Content-Type": "text/html; charset=utf-8",
    "Cache-Control": "no-store",
  });
  res.end(html);
});

server.listen(port, "127.0.0.1", () => {
  console.log(`Zemberek screenshot demo ready at:`);
  console.log(`  http://localhost:${port}`);
  console.log(`  http://localhost:${port}/?clean=1&theme=light   (clean 1280x800 capture mode)`);
  console.log(`Press Ctrl+C to stop.`);
});
