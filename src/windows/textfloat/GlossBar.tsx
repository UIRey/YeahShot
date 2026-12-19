import { useEffect, useState } from "react";
import { Copy, Volume2, Globe, LoaderCircle } from "lucide-react";

export type Gloss = {
  contextualTranslation: string;
  literalTranslation: string;
  candidates: string[];
  phonetic: string;
  posGloss: string[];
};
export function GlossBar({
  source,
  meaning,
  detail,
  pending,
  expand,
  lookup,
  copy,
}: {
  source: string;
  meaning: string;
  detail: string;
  pending: boolean;
  expand?: { label: string; apply: () => void };
  lookup?: () => void;
  copy: (value: string) => void;
}) {
  const [waiting, setWaiting] = useState(false);
  useEffect(() => {
    setWaiting(false);
    if (!pending) return;
    const timer = setTimeout(() => setWaiting(true), 120);
    return () => clearTimeout(timer);
  }, [pending, source]);
  const [voices, setVoices] = useState<SpeechSynthesisVoice[]>([]);
  useEffect(() => {
    const speech = window.speechSynthesis;
    if (!speech) return;
    const update = () =>
      setVoices(speech.getVoices().filter((v) => v.localService));
    update();
    speech.addEventListener("voiceschanged", update);
    return () => {
      speech.removeEventListener("voiceschanged", update);
      speech.cancel();
    };
  }, []);
  const lang = /[\u3040-\u30ff]/.test(source)
    ? "ja"
    : /[\uac00-\ud7af]/.test(source)
      ? "ko"
      : /\p{Script=Han}/u.test(source)
        ? "zh"
        : "en";
  const voice = voices.find((v) => v.lang.toLowerCase().startsWith(lang));
  const read = () => {
    if (!voice) return;
    const audio = new SpeechSynthesisUtterance(source);
    audio.voice = voice;
    audio.lang = voice.lang;
    speechSynthesis.cancel();
    speechSynthesis.speak(audio);
  };
  const text = meaning || detail || (pending ? "正在查询…" : "暂无对应译文");
  return (
    <div className="rsGlossBar" role="group" aria-label="选词译义">
      <span title={source}>{source}</span>
      <span aria-hidden>→</span>
      <strong
        aria-live="polite"
        title={[text, meaning && detail].filter(Boolean).join(" · ")}
      >
        {text}
      </strong>
      {meaning && detail && <small>{detail}</small>}
      {expand && (
        <button
          className="rsExpand"
          title={"扩选 " + expand.label}
          onClick={expand.apply}
        >
          <span>扩选 · {expand.label}</span>
        </button>
      )}
      {pending
        ? waiting && <LoaderCircle className="animate-spin" />
        : lookup && (
            <button
              title="查语境（将选词和附近句子发送至 Google 翻译）"
              onClick={lookup}
            >
              <Globe />
            </button>
          )}
      {voice && (
        <button title="本地朗读选词" onClick={read}>
          <Volume2 />
        </button>
      )}
      {meaning && (
        <button title="复制对应译文" onClick={() => copy(meaning)}>
          <Copy />
        </button>
      )}
    </div>
  );
}
