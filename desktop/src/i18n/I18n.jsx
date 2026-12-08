// React side of `i18n/index.js`: components call `useT()` so they re-render
// when the language changes — including memoised ones, which a module-level
// `t` alone would leave showing the old language.
import { createContext, Fragment, useContext, useEffect, useMemo, useState } from "react";
import { getLanguage, setLanguage, subscribe, translate, translatePlural, applyDocumentLanguage } from "./index.js";

const LangContext = createContext(null);

export function I18nProvider({ children }) {
  const [lang, setLang] = useState(getLanguage);
  useEffect(() => {
    applyDocumentLanguage();
    return subscribe(setLang);
  }, []);
  return <LangContext.Provider value={lang}>{children}</LangContext.Provider>;
}

function useLang() {
  // Outside a provider (a component test), follow the module's language.
  const ctx = useContext(LangContext);
  return ctx ?? getLanguage();
}

/// Like `t`, but a placeholder may be filled with a React element:
/// `tj("Delete {name}?", { name: <strong>{name}</strong> })`. Word order
/// differs between languages, so markup is placed by the translation, never by
/// concatenating translated halves around it.
function rich(lang, text, vars) {
  const parts = translate(lang, text).split(/\{(\w+)\}/);
  return parts.map((p, i) => {
    if (i % 2 === 0) return p ? <Fragment key={i}>{p}</Fragment> : null;
    return <Fragment key={i}>{vars && p in vars ? vars[p] : `{${p}}`}</Fragment>;
  });
}

/// `const { t, tn, tj, lang, setLanguage } = useT();`
export function useT() {
  const lang = useLang();
  return useMemo(
    () => ({
      lang,
      setLanguage,
      t: (text, vars) => translate(lang, text, vars),
      tn: (n, one, other, vars) => translatePlural(lang, n, one, other, vars),
      tj: (text, vars) => rich(lang, text, vars),
    }),
    [lang],
  );
}
