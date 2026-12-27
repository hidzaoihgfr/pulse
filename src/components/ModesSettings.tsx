import { Check, Layers, Pencil, Play, Plus, Square, Trash2, TriangleAlert } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { errorMessage, invoke, listen } from "../lib/ipc";
import { useApp } from "../lib/store";
import type { JarvisMode } from "../lib/types";
import { Row } from "./JarvisSettings";
import { Banner, CardTitle, Confirm, Glass, Switch } from "./ui";

const EXAMPLES = ["Ouvre Discord", "Mets le fond d'écran Aurore", "Mets Chrome à 30 %", "Range toutes les fenêtres", "Rejoins le vocal Général", "Coupe tes alertes"];

/** Écriture d'un mode : une phrase par ligne, vérifiée pendant la frappe. */
function Editor({ mode, onDone }: { mode: JarvisMode | null; onDone: () => void }) {
  const [name, setName] = useState(mode?.name ?? "");
  const [text, setText] = useState(mode?.steps.join("\n") ?? "");
  const [withGames, setWithGames] = useState(mode?.withGames ?? false);
  const [why, setWhy] = useState<(string | null)[]>([]);
  const [error, setError] = useState<string | null>(null);
  const lines = text.split("\n");
  useEffect(() => {
    const id = window.setTimeout(() => invoke<(string | null)[]>("modes_check", { steps: text.split("\n") }).then(setWhy).catch(() => {}), 250);
    return () => window.clearTimeout(id);
  }, [text]);
  const save = async () => {
    try {
      await invoke("modes_save", { mode: { name, steps: lines, withGames }, old: mode?.name ?? null });
      onDone();
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  const bad = lines.map((l, i) => ({ l, w: l.trim() ? why[i] : null })).filter((x) => x.w);
  return (
    <Glass>
      <CardTitle icon={<Layers size={15} />}>{mode ? `Mode ${mode.name.toLowerCase()}` : "Nouveau mode"}</CardTitle>
      <form onSubmit={(e) => { e.preventDefault(); save(); }}>
        <input className="input" style={{ width: "100%", height: "2.2rem", marginBottom: 10 }} value={name} onChange={(e) => setName(e.target.value)} placeholder="Nom, ex. Streaming" aria-label="Nom du mode" maxLength={30} autoFocus />
        <textarea className="input" style={{ width: "100%", minHeight: 170, padding: "0.7rem 0.8rem", lineHeight: 1.7, resize: "vertical" }} value={text} onChange={(e) => setText(e.target.value)} placeholder={"Une phrase par ligne, comme vous la diriez à Jarvis :\nOuvre OBS\nCoupe les notifications"} aria-label="Actions du mode" spellCheck={false} />
        <div className="row" style={{ flexWrap: "wrap", gap: 6, margin: "8px 0 4px" }}>
          {EXAMPLES.map((x) => <button key={x} type="button" className="btn ghost sm" onClick={() => setText((t) => (t.trim() ? `${t.trimEnd()}\n${x}` : x))}><Plus size={12} /> {x}</button>)}
        </div>
        {bad.map((x) => <div key={x.l} className="row" style={{ gap: 8, fontSize: "0.8rem", color: "var(--warn)", padding: "4px 0" }}><TriangleAlert size={13} /> « {x.l.trim()} » : {x.w}</div>)}
        <Row label="Suivre mes parties" hint="Se lance quand un jeu passe en plein écran, et se défait quand vous le quittez">
          <Switch on={withGames} onChange={setWithGames} label="Suivre mes parties" />
        </Row>
        {error && <div style={{ marginTop: 10 }}><Banner kind="err">{error}</Banner></div>}
        <div className="row" style={{ justifyContent: "flex-end", gap: 8, marginTop: 14 }}>
          <button type="button" className="btn sm ghost" onClick={onDone}>Annuler</button>
          <button className="btn sm primary" disabled={!name.trim() || !text.trim() || bad.length > 0}><Check size={13} /> Enregistrer</button>
        </div>
      </form>
    </Glass>
  );
}

/** Les modes : plusieurs actions d'un coup, et tout redevient comme avant d'un mot. */
export function ModesSettings() {
  const { fail, toast } = useApp();
  const [modes, setModes] = useState<JarvisMode[] | null>(null);
  const [on, setOn] = useState<string | null>(null);
  const [edit, setEdit] = useState<JarvisMode | "new" | null>(null);
  const [remove, setRemove] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const load = useCallback(() => invoke<{ modes: JarvisMode[]; on: string | null } | null>("modes_list").then((r) => { if (r) { setModes(r.modes); setOn(r.on); } }).catch(fail), [fail]);
  useEffect(() => {
    load();
    const off = listen<string>("jarvis://changed", (t) => t === "modes" && load());
    return () => void off.then((f) => f());
  }, [load]);
  if (!modes) return null;
  if (edit) return <Editor mode={edit === "new" ? null : edit} onDone={() => { setEdit(null); load(); }} />;

  const run = async (name: string, start: boolean) => {
    setBusy(true);
    try {
      toast(await invoke<string>("modes_run", { name, on: start }), "ok");
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
      load();
    }
  };
  return (
    <>
      <Glass>
        <CardTitle icon={<Layers size={15} />} right={<button className="btn sm" onClick={() => setEdit("new")}><Plus size={13} /> Nouveau</button>}>Modes</CardTitle>
        <div className="muted" style={{ fontSize: "0.86rem", lineHeight: 1.55 }}>
          Plusieurs actions d'un coup : dites « mode jeu ». Puis « quitte le mode jeu », et tout redevient comme avant. À la voix aussi : « crée un mode streaming : ouvre OBS et coupe les notifications ».
        </div>
      </Glass>
      {modes.map((m, i) => (
        <Glass key={m.name} delay={0.03 * (i + 1)}>
          <CardTitle
            icon={<Layers size={15} />}
            right={
              <div className="row" style={{ gap: 6 }}>
                {on === m.name && <span className="badge ok">En cours</span>}
                <button className="btn sm" disabled={busy} onClick={() => run(m.name, on !== m.name)}>{on === m.name ? <><Square size={11} fill="currentColor" /> Quitter</> : <><Play size={12} /> Lancer</>}</button>
                <button className="btn ghost sm icon-btn" aria-label={`Modifier le mode ${m.name}`} title="Modifier" onClick={() => setEdit(m)}><Pencil size={13} /></button>
                <button className="btn ghost sm icon-btn" aria-label={`Supprimer le mode ${m.name}`} title="Supprimer" onClick={() => setRemove(m.name)}><Trash2 size={13} /></button>
              </div>
            }
          >
            {m.name}
          </CardTitle>
          <ol className="mode-steps">{m.steps.map((s, k) => <li key={k}>{s}</li>)}</ol>
          {m.withGames && <div className="faint" style={{ fontSize: "0.77rem", marginTop: 8 }}>Suit vos parties.</div>}
        </Glass>
      ))}
      <Confirm open={remove != null} text={`Supprimer le mode ${remove ?? ""} ?`} onCancel={() => setRemove(null)} onConfirm={() => { const name = remove; setRemove(null); invoke("modes_delete", { name }).then(load).catch(fail); }} />
    </>
  );
}
