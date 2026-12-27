import { ExternalLink, Link2, Unlink } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { errorMessage, invoke, openExternal } from "../lib/ipc";
import { useApp } from "../lib/store";
import { Banner } from "./ui";

interface DiscordState {
  clientId: string;
  hasSecret: boolean;
  linked: boolean;
  redirect: string;
}

const field = { flex: 1, minWidth: 180, height: "1.95rem", fontSize: "0.8rem" } as const;

/** Relie Discord à Jarvis, pour les salons vocaux, le micro et le casque. */
export function DiscordConnect() {
  const { fail, toast } = useApp();
  const [s, setS] = useState<DiscordState | null>(null);
  const [open, setOpen] = useState(false);
  const [id, setId] = useState("");
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const load = useCallback(() => invoke<DiscordState | null>("discord_state").then((r) => { if (r) { setS(r); setId(r.clientId); } }).catch(() => {}), []);
  useEffect(() => {
    load();
  }, [load]);
  if (!s) return null;

  const link = async () => {
    setBusy(true);
    setError(null);
    try {
      await invoke("discord_link", { clientId: id, secret: secret || null });
      setSecret("");
      setOpen(false);
      toast("Discord est relié : dites « rejoins le vocal Général »", "ok");
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
      load();
    }
  };

  if (s.linked && !open)
    return (
      <div className="row" style={{ gap: 10 }}>
        <span className="badge ok live"><span className="dot" /> Relié</span>
        <span className="faint" style={{ flex: 1, fontSize: "0.77rem" }}>« Rejoins le vocal Général », « coupe mon micro », « écris à Tom sur Discord : j'arrive ».</span>
        <button className="btn sm danger" onClick={() => invoke("discord_unlink").then(load).catch(fail)}><Unlink size={13} /> Délier</button>
      </div>
    );
  return (
    <div>
      <div className="row" style={{ gap: 10 }}>
        <span className="faint" style={{ flex: 1, fontSize: "0.77rem", lineHeight: 1.45 }}>Pour rejoindre un vocal et couper votre micro à la voix. Écrire un message marche déjà, sans rien relier.</span>
        {!open && <button className="btn sm" onClick={() => setOpen(true)}><Link2 size={13} /> Relier</button>}
      </div>
      {open && (
        <form style={{ marginTop: 12 }} onSubmit={(e) => { e.preventDefault(); link(); }}>
          <ol className="mode-steps" style={{ marginBottom: 12 }}>
            <li>
              Ouvrez la page de vos applications Discord, puis « New Application », et nommez-la Jarvis.{" "}
              <button type="button" className="link" onClick={() => openExternal("https://discord.com/developers/applications").catch(() => {})}>Ouvrir la page <ExternalLink size={11} /></button>
            </li>
            <li>Dans « OAuth2 », ajoutez <strong className="num" style={{ userSelect: "text" }}>{s.redirect}</strong> aux « Redirects » et enregistrez.</li>
            <li>Sur la même page, copiez « Client ID », puis « Client Secret » (bouton « Reset Secret »).</li>
            <li>Collez-les ici, avec Discord ouvert : il vous demandera votre accord.</li>
          </ol>
          <div className="row" style={{ gap: 8, flexWrap: "wrap" }}>
            <input className="input" style={field} value={id} onChange={(e) => setId(e.target.value)} placeholder="Client ID" aria-label="Client ID" autoComplete="off" />
            <input className="input" style={field} type="password" value={secret} onChange={(e) => setSecret(e.target.value)} placeholder={s.hasSecret ? "Déjà enregistré" : "Client Secret"} aria-label="Client Secret" autoComplete="off" />
            <button type="button" className="btn sm ghost" onClick={() => { setOpen(false); setError(null); }}>Annuler</button>
            <button className="btn sm primary" disabled={busy || !id.trim() || (!secret.trim() && !s.hasSecret)}>{busy ? "Acceptez dans Discord…" : "Relier"}</button>
          </div>
          {error && <div style={{ marginTop: 10 }}><Banner kind="err">{error}</Banner></div>}
          <div className="faint" style={{ fontSize: "0.77rem", lineHeight: 1.5, marginTop: 10 }}>
            Le code secret va dans le coffre-fort de Windows. Jarvis n'envoie jamais un message à votre place : il l'écrit, et c'est vous qui appuyez sur Entrée.
          </div>
        </form>
      )}
    </div>
  );
}
