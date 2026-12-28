// Jarvis lit des documents, regarde l'écran et cite des mails, sur un vrai Windows. node documents.mjs <pulse.exe>
import { execFileSync, spawn } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, openSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer as web } from "node:http";
import { createServer as tcp } from "node:net";
import { join, resolve } from "node:path";
import { chromium } from "playwright-core";

const [exe] = process.argv.slice(2);
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
let failed = 0, photos = 40, page;

// ---- Des papiers, dont un scanné, un abîmé et un qui n'a rien à faire là.
const papers = resolve("papiers");
rmSync(papers, { recursive: true, force: true });
mkdirSync(join(papers, "maison"), { recursive: true });
const sample = (f) => join("src-tauri", "essai", f);
copyFileSync(sample("bail.pdf"), join(papers, "maison", "bail-nantes.pdf"));
copyFileSync(sample("notice.docx"), join(papers, "notice café.docx"));
copyFileSync(sample("scan.pdf"), join(papers, "aspirateur.pdf"));
writeFileSync(join(papers, "casse.pdf"), "%PDF-1.7 ceci n'est pas un vrai PDF");
writeFileSync(join(papers, "programme.exe"), "rien");

// ---- Une fausse IA : elle sait voir, et garde tout ce qu'on lui montre.
const seen = [];
let images = 0, asleep = true;
web((q, r) => {
  let b = "";
  q.on("data", (d) => (b += d));
  q.on("end", () => {
    if (asleep) return void r.destroy();
    r.setHeader("content-type", "application/json");
    const send = (v) => r.end(JSON.stringify(v));
    if (q.url === "/api/tags") return send({ models: [{ name: "ministral-3:8b", size: 6e9 }] });
    if (q.url === "/api/show") return send({ capabilities: ["completion", "tools", "vision"] });
    if (q.url === "/api/version") return send({ version: "0.30.0" });
    if (q.url !== "/api/chat") return send({});
    const v = JSON.parse(b);
    seen.push(b);
    const last = v.messages.at(-1);
    if (last.images) writeFileSync(`vu-${++images}.png`, Buffer.from(last.images[0], "base64"));
    const say = (content) => send({ message: { role: "assistant", content }, done: true });
    if (v.format?.properties?.trouve) {
      const n = last.content.includes("préavis d'un mois") ? Number(last.content.split("préavis d'un mois")[0].match(/Extrait (\d+)/g).at(-1).slice(8)) : 1;
      return say(JSON.stringify({ trouve: true, extrait: n, reponse: "Tu peux partir quand tu veux, avec un préavis d'un mois." }));
    }
    if (v.format) return say(JSON.stringify({ mots: [] }));
    if (last.images) return void setTimeout(() => say("L'installation manque de place sur le disque C. Libérez de l'espace, puis réessayez."), 4000);
    say("D'accord.");
  });
}).listen(11434, "127.0.0.1");

// ---- Une fausse boîte Gmail.
const mail = [];
tcp((s) => {
  s.on("error", () => {});
  s.write("* OK Gimap ready\r\n");
  let buf = "";
  s.on("data", (d) => {
    buf += d;
    for (let i; (i = buf.indexOf("\r\n")) >= 0; ) {
      const line = buf.slice(0, i);
      buf = buf.slice(i + 2);
      const tag = line.split(" ")[0], cmd = line.slice(tag.length + 1);
      mail.push(cmd.startsWith("LOGIN") ? "LOGIN" : cmd);
      if (cmd.startsWith("LOGIN") && !cmd.includes("abcdefghijklmnop")) s.write(`${tag} NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)\r\n`);
      else if (cmd.startsWith("UID SEARCH")) s.write(`* SEARCH 41 57\r\n${tag} OK\r\n`);
      else if (cmd.startsWith("UID FETCH")) {
        const h = (f, o) => `From: ${f}\r\nSubject: ${o}\r\n\r\n`;
        const a = h("=?UTF-8?Q?H=C3=A9l=C3=A8ne_Garnier?= <h@exemple.fr>", "=?UTF-8?Q?=C3=89tat_des_lieux_:_mardi_=C3=A0_9_h?="), b2 = h('"Transports Lynx" <colis@exemple.fr>', "Votre colis arrive demain");
        s.write(`* 3 FETCH (UID 41 BODY[HEADER.FIELDS (FROM SUBJECT)] {${a.length}}\r\n${a})\r\n* 9 FETCH (UID 57 BODY[HEADER.FIELDS (FROM SUBJECT)] {${b2.length}}\r\n${b2})\r\n${tag} OK\r\n`);
      } else s.write(`${tag} OK\r\n`);
    }
  });
}).listen(8143, "127.0.0.1");

// ---- L'application
const err = openSync("err3.txt", "a");
const child = spawn(exe, [], { stdio: ["ignore", err, err], env: { ...process.env, RUST_BACKTRACE: "1", PULSE_GMAIL: "127.0.0.1:8143" } });
let ended = null;
child.on("exit", (code) => (ended = code));
for (let i = 0; i < 80 && !page && ended === null; i++) {
  await wait(500);
  try {
    const browser = await chromium.connectOverCDP("http://127.0.0.1:9222");
    page = browser.contexts().flatMap((c) => c.pages()).find((p) => p.url().startsWith("http") && !p.url().includes("jarvis"));
  } catch {}
}
if (!page) { console.log("fenêtre introuvable", ended); process.exit(2); }
const call = (cmd, args) => page.evaluate(([c, a]) => window.__TAURI_INTERNALS__.invoke(c, a), [cmd, args]);
const ask = async (question) => (await call("jarvis_ask", { question })) ?? { text: "" };
const step = async (name, job) => {
  if (ended !== null) return;
  const t = Date.now();
  let note;
  try { note = (await job()) ?? ""; } catch (e) { note = "ÉCHEC : " + String(e.message ?? e).split("\n")[0]; failed++; }
  console.log(`${ended !== null ? `PLANTAGE ${ended}` : "ok"} | ${name} | ${Date.now() - t} ms | ${String(note).slice(0, 700)}`);
};
const need = (ok, v) => { if (!ok) throw new Error(JSON.stringify(v)); return typeof v === "string" ? v : JSON.stringify(v); };
const until = async (job, ms = 8000) => { const end = Date.now() + ms; for (;;) { const r = await job(); if (r) return r; if (Date.now() > end) return null; await wait(200); } };
const ps = (...a) => execFileSync("powershell", ["-NoProfile", ...a], { encoding: "utf8", maxBuffer: 1 << 26 });
const shots = (out) => { console.log(out.split(/\r?\n/).filter((l) => l.startsWith("PHOTO|")).map((l) => l.replace("PHOTO", `PHOTO${photos}`)).join("\n")); photos++; };
const look = (title, photo) => {
  const out = ps("-File", ".github\\essai\\fenetre.ps1", title, ...(photo ? ["-photo"] : []));
  if (photo) shots(out);
  return JSON.parse(out.split(/\r?\n/)[0]);
};
const picture = (file) => { console.log(readFileSync(file).toString("base64").match(/.{1,300}/g).map((l) => `PHOTO${photos}|${l}`).join("\n")); photos++; };
const data = join(process.env.APPDATA, "app.pulse.dashboard");
const kept = (text) => readdirSync(data).filter((f) => f.startsWith("documents.db")).some((f) => readFileSync(join(data, f)).includes(Buffer.from(text)));

await wait(5000);
await step("aucun document : il dit comment faire", async () => { const a = await ask("Résume ce document"); return need(a.text.includes("Déposez un fichier"), a.text); });
await step("tout le disque est refusé", async () => { let why = ""; try { await call("documents_add", { path: "C:\\" }); } catch (e) { why = String(e.message); } return need(why.includes("tout le disque"), why); });
await step("un dossier est lu, sans être demandé deux fois", async () => {
  await call("documents_add", { path: papers });
  const s = await until(async () => { const s = await call("documents_state"); return s.total === 3 && s.left === 0 && s; }, 60000);
  return need(s && s.unreadable.length === 1 && s.unreadable[0].name === "casse.pdf", s ?? (await call("documents_state")));
});
await step("sans IA : le passage exact, et sa page", async () => {
  const a = await ask("Que dit mon bail sur la résiliation ?");
  const q = a.quotes[0];
  return need(q?.name === "bail-nantes.pdf" && q.page === 3 && q.text.includes("préavis d'un mois") && a.private, { a: a.text, note: a.note, q });
});
await step("une page scannée est lue par Windows", async () => {
  const a = await ask("Cherche dans mes documents la garantie de l'aspirateur");
  return need(a.quotes[0]?.name === "aspirateur.pdf" && /24 mois/.test(a.quotes[0].text), { a: a.text, q: a.quotes[0] });
});
await step("Word", async () => { const a = await ask("Que dit la notice sur le voyant rouge ?"); return need(a.quotes[0]?.name === "notice café.docx" && a.quotes[0].text.includes("réservoir est vide"), a.quotes[0]); });
await step("ce qui n'y est pas", async () => { const a = await ask("Que disent mes documents sur les hippopotames ?"); return need(a.quotes.length === 0, a.text); });
await step("une question d'argent reste une question d'argent", async () => { const a = await ask("Combien j'ai dépensé en restaurants ce mois-ci ?"); return need(!a.private && a.quotes.length === 0, a.text); });
await step("le document s'ouvre à la bonne page", async () => {
  const a = await ask("Que dit mon bail sur la résiliation ?");
  await call("documents_open", { id: a.quotes[0].id, page: 3 });
  const cmd = await until(() => { const c = ps("-Command", "(Get-CimInstance Win32_Process -Filter \"Name='msedge.exe'\").CommandLine"); return c.includes("page=3") && c.split(/\r?\n/).find((l) => l.includes("page=3")); }, 15000);
  ps("-Command", "Stop-Process -Name msedge -Force -ErrorAction SilentlyContinue");
  return need(cmd, cmd ?? "Edge ne s'est pas ouvert à la page 3");
});

asleep = false;
await wait(20500);
await step("avec l'IA : une réponse, vérifiable", async () => {
  const a = await until(async () => { const a = await ask("Que dit mon bail sur la résiliation ?"); return a.by === "ai" && a; }, 25000);
  return need(a && a.text === "Vous pouvez partir quand vous voulez, avec un préavis d'un mois." && a.quotes[0].page === 3 && !seen.at(-1).includes('"tools"'), { a: a?.text, q: a?.quotes?.[0]?.page });
});

spawn("cobayes\\Dossier.exe", [resolve(sample("bail.pdf"))], { detached: true, stdio: "ignore" });
await until(() => look("Dossier").visible, 10000);
await step("un fichier glissé sur la barre", async () => {
  await call("jarvis_open");
  await wait(2500);
  const b = look("Jarvis"), d = look("Dossier");
  // Une main prend le fichier, va jusqu'à la barre, attend, puis lâche.
  shots(ps("-File", ".github\\essai\\glisser.ps1", String(d.x + 150), String(d.y + 100), String(b.x + 300), String(b.y + 50)));
  const f = await until(async () => { const f = await call("documents_dropped"); return f?.pages && f; }, 15000);
  await wait(700);
  const after = look("Jarvis", true);
  return need(f?.name === "bail.pdf" && f.pages === 3 && after.visible, { f, after, dépôt: existsSync("depot.txt") ? readFileSync("depot.txt", "utf8").trim() : "rien" });
});
await step("les questions portent sur lui", async () => {
  const a = await ask("C'est quoi le préavis ?");
  const b = await ask("J'ai quoi demain ?");
  return need(a.quotes[0]?.id === 0 && a.quotes[0].page === 3 && !b.private, [a.text, b.text]);
});
await step("retiré pendant sa lecture, il ne revient pas", async () => {
  await call("documents_leave");
  await wait(1500);
  return need((await call("documents_dropped")) === null, "parti");
});
await step("nouvelle conversation : le fichier est oublié", async () => { await call("jarvis_reset"); return need((await call("documents_dropped")) === null, "oublié"); });
ps("-Command", "Stop-Process -Name Dossier -Force -ErrorAction SilentlyContinue");

spawn("cobayes\\Installation.exe", [], { detached: true, stdio: "ignore" });
await until(() => look("Installation de Rocket Arena").visible, 10000);
await step("« c'est quoi cette erreur ? » : il demande d'abord", async () => {
  const n = images, a = await ask("C'est quoi cette erreur ?");
  return need(a.offer?.startsWith("Regarde mon écran") && images === n, a.text);
});
await step("« oui » : il regarde, le liseré se voit", async () => {
  await call("jarvis_open");
  await wait(1500);
  ps("-Command", "(New-Object -ComObject WScript.Shell).AppActivate('Installation de Rocket Arena')");
  await wait(600);
  await call("jarvis_open");
  await wait(900);
  const n = images;
  const answer = ask("oui");
  await wait(500);
  look("Jarvis", true);
  const a = await answer;
  picture(`vu-${images}.png`);
  const text = JSON.parse(seen.at(-1)).messages.at(-1).content;
  const size = readFileSync(`vu-${images}.png`);
  const [w, h] = [size.readUInt32BE(16), size.readUInt32BE(20)];
  return need(images === n + 1 && a.private && a.note.includes("déjà effacée") && /disque insuffisant/i.test(text) && !/Demandez|Jarvis/.test(text.split("Texte qu'on y lit")[1] ?? "") && w < 660 && h < 340, { a: a.text, note: a.note, w, h, lu: text.slice(0, 260) });
});
await step("rien de l'écran n'est écrit sur le disque", async () => {
  const recent = [data, process.env.TEMP].flatMap((d) => readdirSync(d, { recursive: true }).map((f) => join(d, String(f)))).filter((f) => /\.(png|bmp|jpe?g)$/i.test(f) && !/EBWebView/.test(f)).filter((f) => { try { return Date.now() - statSync(f).mtimeMs < 60000; } catch { return false; } });
  return need(recent.length === 0, recent);
});
await step("jamais pendant un jeu", async () => {
  const game = "C:\\jeux\\steamapps\\common\\Jeu d'essai\\jeu.exe";
  const g = spawn(game, [], { stdio: "ignore" });
  await wait(3000);
  const n = images, a = await ask("Regarde mon écran, qu'est-ce que je fais ?");
  g.kill();
  await wait(2500);
  return need(images === n && a.text.includes("jeu"), a.text);
});
await step("éteint dans les réglages, il refuse", async () => {
  await call("documents_configure", { aloud: false, screen: false });
  const n = images, a = await ask("Regarde mon écran");
  await call("documents_configure", { aloud: false, screen: true });
  return need(images === n && a.text.includes("Paramètres"), a.text);
});

await step("Gmail : un mauvais mot de passe n'est pas gardé", async () => {
  const no = async (p) => { try { await call("mails_link", { address: "lea@exemple.fr", password: p }); return "accepté"; } catch (e) { return String(e.message); } };
  const said = [await no("mon-mot-de-passe"), await no("zzzz zzzz zzzz zzzz")];
  return need(said.every((s) => s.includes("mot de passe d'application")) && !(await call("mails_state")).linked, said);
});
await step("Gmail : relié, en lecture seule", async () => {
  const r = await call("mails_link", { address: "lea@exemple.fr", password: "abcd efgh ijkl mnop" });
  const s = await call("mails_state");
  const a = await ask("J'ai des mails importants ?");
  const wrote = mail.filter((c) => /STORE|COPY|MOVE|EXPUNGE|APPEND|^SELECT|BODY\[(?!HEADER)/.test(c));
  return need(r.count === 2 && s.linked && !JSON.stringify(s).includes("abcd") && a.blocks[0].lines[1].value === "État des lieux : mardi à 9 h" && mail.includes("EXAMINE INBOX") && wrote.length === 0, [a.text, a.blocks[0], [...new Set(mail)]]);
});
await step("le point du matin les cite", async () => {
  const n = await call("initiatives_try");
  await wait(2500);
  look("Jarvis", true);
  return need(n.text.includes("2 mails importants vous attendent") && !n.text.includes("Garnier") && n.aloud === null && n.blocks.some((b) => b.title === "Mails importants"), [n.text, n.blocks.map((b) => b.title)]);
});
await step("aucune IA n'a vu un mail", async () => { await ask("Tu penses quoi de ma journée ?"); return need(!seen.some((s) => /Lynx|colis arrive|mardi à 9 h/.test(s)), `${seen.length} demandes relues`); });
await step("délier efface l'accès", async () => { await call("mails_unlink"); const a = await ask("Lis mes mails"); return need(!(await call("mails_state")).linked && a.text.includes("Connexions"), a.text); });

await step("retirer le dossier efface ce qui en a été lu", async () => {
  const before = kept("lettre recommandée");
  await call("documents_remove", { path: papers });
  const s = await call("documents_state");
  await wait(500);
  return need(before && s.total === 0 && !kept("lettre recommandée"), { avant: before, après: kept("lettre recommandée"), total: s.total });
});
await step("au repos, il ne coûte rien de plus", async () => {
  await call("jarvis_hide");
  await wait(4000);
  const cost = () => JSON.parse(ps("-Command", "$p = Get-Process pulse; @{ n = @($p).Count; cpu = ($p | Measure-Object CPU -Sum).Sum; mo = [int](($p | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB) } | ConvertTo-Json -Compress"));
  const a = cost(), t = Date.now();
  await wait(15000);
  const b = cost();
  const cpu = ((b.cpu - a.cpu) / ((Date.now() - t) / 1000)) * 100;
  return need(b.n === 1 && cpu < 6, `${cpu.toFixed(1)} % d'un cœur, ${b.mo} Mo, ${b.n} programme`);
});
if (ended === null) child.kill();
ps("-Command", "Stop-Process -Name Installation -Force -ErrorAction SilentlyContinue");
process.exit(ended !== null ? 1 : failed ? 2 : 0);
