import { Brain, Gamepad2, Heart, Plus, Repeat, Rocket, Trash2, UserRound, type LucideIcon } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { invoke, listen } from "../lib/ipc";
import { useApp } from "../lib/store";
import type { MemoryFact, MemoryState } from "../lib/types";
import { Row } from "./JarvisSettings";
import { CardTitle, Confirm, Empty, Glass, Switch } from "./ui";

const KINDS: Record<MemoryFact["kind"], { label: string; icon: LucideIcon }> = {
  vous: { label: "Vous", icon: UserRound },
  gout: { label: "Vos goûts", icon: Heart },
  jeu: { label: "Vos jeux", icon: Gamepad2 },
  projet: { label: "Vos projets", icon: Rocket },
  habitude: { label: "Vos habitudes", icon: Repeat },
};
const HOW: Record<MemoryFact["source"], string> = { demande: "à votre demande", entendu: "au passage", page: "écrit ici" };
const day = (at: number) => new Date(at * 1000).toLocaleDateString("fr-FR", { day: "numeric", month: "long" });

/** Tout ce que Jarvis sait de l'utilisateur : visible en entier, et effaçable d'un clic. */
export function MemorySettings() {
  const { fail, toast } = useApp();
  const [s, setS] = useState<MemoryState | null>(null);
  const [text, setText] = useState("");
  const [clear, setClear] = useState(false);
  const load = useCallback(() => invoke<MemoryState | null>("memory_state").then((r) => r && setS(r)).catch(fail), [fail]);
  useEffect(() => {
    load();
    const off = listen<string>("jarvis://changed", (t) => t === "memory" && load());
    return () => void off.then((f) => f());
  }, [load]);
  if (!s) return null;

  const run = async (cmd: string, args: Record<string, unknown> = {}, done?: string) => {
    try {
      await invoke(cmd, args);
      if (done) toast(done, "ok");
      await load();
      return true;
    } catch (e) {
      fail(e);
      return false;
    }
  };

  return (
    <>
      <Glass>
        <CardTitle icon={<Brain size={15} />}>Mémoire de Jarvis</CardTitle>
        <Row label="Retenir au passage" hint="Un goût, un jeu, un projet, une habitude, dits à la voix ou écrits à Jarvis. Coupé, il ne retient que si vous dites « retiens que… »">
          <Switch on={s.config.learn} onChange={(learn) => run("memory_configure", { value: { learn } })} label="Retenir au passage" />
        </Row>
        <form className="row" style={{ gap: 8, marginTop: 14 }} onSubmit={async (e) => { e.preventDefault(); if (text.trim() && (await run("memory_add", { text }))) setText(""); }}>
          <input className="input" style={{ flex: 1, height: "2.1rem", fontSize: "0.84rem" }} value={text} onChange={(e) => setText(e.target.value)} placeholder="Mon jeu préféré est Rocket League" aria-label="Quelque chose à retenir" maxLength={240} />
          <button className="btn sm" disabled={!text.trim()}><Plus size={13} /> Ajouter</button>
        </form>
        <div className="faint" style={{ fontSize: "0.77rem", lineHeight: 1.5, marginTop: 10 }}>
          Tout reste sur ce PC. Rien n'est joint à un envoi à Claude, et les messages que vous recevez n'y entrent jamais.
        </div>
      </Glass>

      {s.facts.length === 0 && (
        <Glass delay={0.04}>
          <Empty icon={<Brain size={22} />} title="Il ne sait encore rien de vous">Dites-lui « retiens que mon frère s'appelle Tom », ou parlez-lui simplement de vos jeux et de vos projets.</Empty>
        </Glass>
      )}
      {(Object.keys(KINDS) as MemoryFact["kind"][]).map((k, i) => {
        const list = s.facts.filter((f) => f.kind === k);
        const { label, icon: Icon } = KINDS[k];
        return list.length > 0 && (
          <Glass key={k} delay={0.04 + i * 0.02}>
            <CardTitle icon={<Icon size={15} />}>{label}</CardTitle>
            {list.map((f) => (
              <Row key={f.id} label={f.text} hint={`${day(f.at)}, ${HOW[f.source]}`}>
                <button className="btn ghost sm icon-btn" aria-label={`Oublier « ${f.text} »`} title="Oublier" onClick={() => run("memory_forget", { id: f.id })}><Trash2 size={14} /></button>
              </Row>
            ))}
          </Glass>
        );
      })}

      {(s.games.length > 0 || s.hour != null) && (
        <Glass delay={0.12}>
          <CardTitle icon={<Gamepad2 size={15} />}>Ce qu'il remarque</CardTitle>
          {s.games.length > 0 && <Row label={`Vous jouez surtout à ${s.games.join(", ")}`} hint="D'après vos parties des 30 derniers jours. Calculé à chaque fois, jamais gardé"><span /></Row>}
          {s.hour != null && <Row label={`Souvent entre ${s.hour} h et ${(s.hour + 3) % 24} h`} hint="Pour l'effacer, supprimez vos parties dans la page PC"><span /></Row>}
        </Glass>
      )}

      {s.facts.length > 0 && (
        <div style={{ display: "flex", justifyContent: "flex-end" }}>
          <button className="btn sm danger" onClick={() => setClear(true)}><Trash2 size={13} /> Tout oublier</button>
        </div>
      )}
      <Confirm open={clear} text="Effacer tout ce que Jarvis sait de vous ? C'est définitif." onCancel={() => setClear(false)} onConfirm={() => { setClear(false); run("memory_clear", {}, "Tout est oublié"); }} />
    </>
  );
}
