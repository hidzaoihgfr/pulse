// Jarvis aux commandes d'un vrai Windows : applications, son, modes, Discord, point du matin. node ordres.mjs <pulse.exe>
import { execFileSync, spawn } from "node:child_process";
import { existsSync, openSync, readFileSync } from "node:fs";
import { createServer as web } from "node:http";
import { createServer as pipe } from "node:net";
import { chromium } from "playwright-core";

const [exe] = process.argv.slice(2);
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
let failed = 0, photos = 0, page;

// ---- Un faux Discord : sa commande locale, et la page qui donne les laissez-passer.
const asked = [];
const frame = (v) => {
  const b = Buffer.from(JSON.stringify(v));
  const h = Buffer.alloc(8);
  h.writeUInt32LE(1, 0), h.writeUInt32LE(b.length, 4);
  return Buffer.concat([h, b]);
};
pipe((s) => {
  let buf = Buffer.alloc(0);
  s.on("error", () => {});
  s.on("data", (d) => {
    buf = Buffer.concat([buf, d]);
    while (buf.length >= 8 && buf.length >= 8 + buf.readUInt32LE(4)) {
      const [op, n] = [buf.readUInt32LE(0), buf.readUInt32LE(4)];
      const v = JSON.parse(buf.subarray(8, 8 + n));
      buf = buf.subarray(8 + n);
      if (op === 0) { s.write(frame({ cmd: "DISPATCH", evt: "READY", data: {} })); continue; }
      asked.push([v.cmd, v.args]);
      const data = { AUTHORIZE: { code: "le-code" }, GET_GUILDS: { guilds: [{ id: "1", name: "Les Potes" }] }, GET_CHANNELS: { channels: [{ id: "10", name: "Général", type: 2 }, { id: "11", name: "Détente", type: 2 }] } }[v.cmd] ?? {};
      s.write(frame({ cmd: v.cmd, nonce: v.nonce, data }));
    }
  });
}).listen("\\\\.\\pipe\\discord-essai-0");
const forms = [];
web((q, r) => {
  let b = "";
  q.on("data", (d) => (b += d));
  q.on("end", () => { forms.push(b); r.setHeader("content-type", "application/json"); r.end(JSON.stringify({ access_token: "passe", refresh_token: "suite", expires_in: 604800 })); });
}).listen(8798);

// ---- L'application
const err = openSync("err2.txt", "a");
const child = spawn(exe, [], { stdio: ["ignore", err, err], env: { ...process.env, RUST_BACKTRACE: "1", PULSE_DISCORD: "discord-essai", PULSE_DISCORD_TOKEN: "http://127.0.0.1:8798/token" } });
let ended = null;
child.on("exit", (code) => (ended = code));
let browser;
for (let i = 0; i < 80 && !page && ended === null; i++) {
  await wait(500);
  try {
    browser = await chromium.connectOverCDP("http://127.0.0.1:9222");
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
  console.log(`${ended !== null ? `PLANTAGE ${ended}` : "ok"} | ${name} | ${Date.now() - t} ms | ${String(note).slice(0, 420)}`);
};
const need = (ok, seen) => { if (!ok) throw new Error(JSON.stringify(seen)); return typeof seen === "string" ? seen : JSON.stringify(seen); };
const until = async (job, ms = 8000) => { const end = Date.now() + ms; for (;;) { const r = await job(); if (r) return r; if (Date.now() > end) return null; await wait(200); } };
const look = (title, photo) => {
  const out = execFileSync("powershell", ["-NoProfile", "-File", ".github\\essai\\fenetre.ps1", title, ...(photo ? ["-photo"] : [])], { encoding: "utf8" }).split(/\r?\n/);
  if (photo) console.log(out.filter((l) => l.startsWith("PHOTO|")).map((l) => l.replace("PHOTO", `PHOTO${20 + photos}`)).join("\n")), photos++;
  return JSON.parse(out[0]);
};
const titles = (name) => execFileSync("powershell", ["-NoProfile", "-Command", `[Console]::OutputEncoding=[Text.Encoding]::UTF8; (Get-Process ${name} -ErrorAction SilentlyContinue).MainWindowTitle`], { encoding: "utf8" }).trim();

await wait(6000);
spawn("cobayes\\Atelier.exe", [], { detached: true, stdio: "ignore" });
await until(() => titles("Atelier"), 10000);

await step("bouton anodin, pressé tout de suite", async () => { const a = await ask("clique sur Suivant dans Atelier"); return need(await until(() => titles("Atelier").includes("suivante")), a.text); });
await step("bouton risqué, il attend un clic", async () => {
  const a = await ask("clique sur Supprimer tout dans Atelier");
  await wait(500);
  const before = titles("Atelier");
  need(a.actions.length === 1 && a.actions[0].danger && !before.includes("supprimé"), { a: a.text, before });
  const refused = await ask("oui");
  need(!titles("Atelier").includes("supprimé"), refused.text);
  await call("jarvis_action_confirm", { id: null });
  return need(await until(() => titles("Atelier").includes("supprimé")), `${a.text} Puis, au clic : ${titles("Atelier")}`);
});
await step("bouton absent", async () => { const a = await ask("clique sur Tartiflette dans Atelier"); return need(a.text.includes("Je ne vois pas"), a.text); });
await step("écrire dans une application", async () => {
  const a = await ask("écris bonjour tout le monde dans Atelier");
  const text = execFileSync("powershell", ["-NoProfile", "-Command", `[Console]::OutputEncoding=[Text.Encoding]::UTF8; Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes; $r=[Windows.Automation.AutomationElement]::RootElement; $w=$r.FindFirst('Children',(New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ProcessIdProperty,(Get-Process Atelier).Id))); $e=$w.FindFirst('Descendants',(New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Edit))); $e.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value`], { encoding: "utf8" }).trim();
  return need(text === "Bonjour tout le monde", { dit: a.text, écrit: text });
});
await step("à gauche", async () => { const a = await ask("mets Atelier à gauche"); await wait(700); const f = look(titles("Atelier")); return need(f.active && f.x <= 0 && f.l > 400, { a: a.text, f }); });
await step("ranger, puis remettre devant", async () => {
  const a = await ask("réduis Atelier");
  await wait(900);
  const hidden = look(titles("Atelier"));
  const b = await ask("passe sur Atelier");
  await wait(900);
  const shown = look(titles("Atelier"));
  return need(hidden.x < -10000 && shown.active, { a: a.text, hidden, b: b.text, shown });
});
await step("son d'une application", async () => {
  const none = await ask("mets Atelier à 30 %");
  await ask("clique sur Jouer un son dans Atelier");
  await wait(1500);
  const a = await ask("mets Atelier à 30 %"), b = await ask("monte le son d'Atelier de 20"), c = await ask("coupe le son d'Atelier");
  return need(none.text.includes("aucun son") && a.text.includes("30 %") && b.text.includes("50 %") && c.text.includes("muet"), [none.text, a.text, b.text, c.text]);
});
await step("son du PC", async () => { const a = await ask("mets le volume du PC à 40 %"), b = await ask("baisse le volume du PC de 10"); return need(a.text.includes("40 %") && b.text.includes("30 %"), [a.text, b.text]); });
await step("application fermée", async () => { const a = await ask("ferme Photoshop"); return need(a.text.includes("pas ouvert"), a.text); });

const GAME = "C:\\jeux\\steamapps\\common\\Jeu d'essai\\jeu.exe";
await step("la fenêtre d'un jeu n'est jamais touchée", async () => {
  if (!existsSync(GAME)) return "pas de faux jeu";
  const g = spawn(GAME, [], { stdio: "ignore" });
  let gone = false;
  g.on("exit", () => (gone = true));
  await wait(2500);
  const seen = [];
  for (const q of ["ferme jeu d'essai", "réduis jeu d'essai", "clique sur OK dans jeu d'essai", "ferme la fenêtre"]) seen.push((await ask(q)).text);
  await wait(800);
  const alive = !gone;
  g.kill();
  await wait(2500);
  return need(alive && seen.every((t) => t.includes("jeu")), seen);
});

await step("créer un mode à la voix", async () => {
  const bad = await ask("crée un mode essai : supprime la dépense sushi et ouvre Notepad");
  const a = await ask("crée un mode essai : mets le volume du PC à 55 %, passe en mode clair et mets le fond d'écran Aurore");
  const r = await call("jarvis_action_confirm", { id: null });
  const m = (await call("modes_list")).modes.find((m) => m.name === "Essai");
  return need(bad.actions.length === 0 && a.actions[0].lines.length === 3 && m?.steps.length === 3, [bad.text, a.text, r.text, m]);
});
await step("lancer le mode : une étape manque, les autres se font", async () => {
  const a = await ask("mode essai");
  const ui = JSON.parse(JSON.stringify(await call("settings_get", { key: "ui" })));
  return need(a.text.includes("GlassDesk n'est pas ouvert") && ui?.theme === "light" && (await call("modes_list")).on === "Essai", [a.text, ui?.theme]);
});
await step("quitter le mode : tout redevient comme avant", async () => {
  const a = await ask("quitte le mode essai");
  const ui = await call("settings_get", { key: "ui" });
  const v = await ask("baisse le volume du PC de 5");
  return need(ui?.theme !== "light" && v.text.includes("25 %") && !(await call("modes_list")).on, [a.text, ui?.theme ?? "sombre", v.text]);
});
await step("un mode inconnu", async () => { const a = await ask("lance le mode raclette"); return need(a.text.includes("pas de mode"), a.text); });

await step("Discord : relier", async () => {
  await call("discord_link", { clientId: "123456789012345678", secret: "un-secret" });
  const s = await call("discord_state");
  return need(s.linked && !JSON.stringify(s).includes("un-secret") && forms[0].includes("code=le-code") && forms[0].includes("client_secret=un-secret"), s);
});
await step("Discord : vocal et micro", async () => {
  const said = [];
  for (const q of ["rejoins le vocal Détente", "coupe mon micro sur Discord", "remets mon micro", "quitte le vocal"]) said.push((await ask(q)).text);
  const did = asked.filter(([c]) => /SELECT|SETTINGS/.test(c));
  return need(did.length === 4 && did[0][1].channel_id === "11" && did[1][1].mute === true && did[2][1].mute === false && did[3][1].channel_id === null, [said, did]);
});
await step("Discord : écrire sans envoyer", async () => {
  const closed = await ask("écris à Tom sur Discord : j'arrive");
  spawn("cobayes\\Discord.exe", [], { detached: true, stdio: "ignore" });
  await until(() => titles("Discord"), 10000);
  await wait(800);
  const a = await ask("écris à Tom sur Discord : j'arrive dans 5 minutes");
  await wait(600);
  const log = readFileSync("discord.txt", "utf8");
  look("Pulse", true);
  return need(closed.text.includes("pas ouvert") && log.includes("ouvert Tom\n") && log.trim().endsWith("Envoyer un message à @Tom = j'arrive dans 5 minutes") && !log.includes("ENTREE") && !log.includes("#général ="), [closed.text, a.text, log.trim().split("\n").slice(-1)]);
});
await step("Discord : une personne inconnue, rien n'est écrit ailleurs", async () => {
  const a = await ask("écris à Gertrude sur Discord : secret");
  await wait(400);
  const log = readFileSync("discord.txt", "utf8");
  return need(a.text.includes("Gertrude") && !log.includes("secret"), a.text);
});

await step("le point du matin", async () => {
  const n = await call("initiatives_try");
  await wait(2500);
  const f = look("Jarvis", true);
  return need(f.visible && !f.active && n.text.startsWith("Bon"), [n.text, f]);
});
await step("tout couper d'un mot", async () => {
  const a = await ask("arrête de me prévenir");
  const off = await call("initiatives_config");
  const b = await ask("réactive tes alertes");
  return need(!off.enabled && (await call("initiatives_config")).enabled, [a.text, b.text]);
});
await step("ranger tout, fermer", async () => {
  const a = await ask("range toutes les fenêtres");
  await wait(1200);
  const f = look(titles("Atelier"));
  await ask("remets les fenêtres");
  const b = await ask("ferme Atelier");
  const gone = await until(() => !titles("Atelier"), 6000);
  return need(f.x < -10000 && gone, [a.text, b.text]);
});
await step("plusieurs ordres d'une traite", async () => { const a = await ask("mets le volume du PC à 50 %, passe en mode clair et ouvre la page finances"); return need(a.done && (await call("settings_get", { key: "ui" })).theme === "light", a.text); });
await step("fin", () => wait(1500));
if (ended === null) child.kill();
process.exit(ended !== null ? 1 : failed ? 2 : 0);
