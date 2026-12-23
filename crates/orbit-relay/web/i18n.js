// Idioma do app. As frases ficam no código em português, como no desktop: `t("Voltar")`. O inglês
// vem de en.js. Trocar de idioma recarrega a página, então o idioma não muda com ela aberta.

import { EN } from "./en.js";

const LANGUAGE_KEY = "orbit-language";

/** "system", "pt" ou "en", como guardado pelos Ajustes. */
export function languageMode(value) {
  return value === "pt" || value === "en" ? value : "system";
}

/** Idioma de um navegador: português se for a primeira escolha dele, senão inglês. */
export function browserLanguage(tag) {
  return /^pt\b/i.test(tag ?? "") ? "pt" : "en";
}

export function savedLanguageMode() {
  try {
    return languageMode(localStorage.getItem(LANGUAGE_KEY));
  } catch {
    return "system";
  }
}

export function saveLanguageMode(mode) {
  try {
    localStorage.setItem(LANGUAGE_KEY, languageMode(mode));
  } catch {
    // Sem armazenamento o app segue o navegador.
  }
}

function currentLanguage() {
  // Fora do navegador (testes) vale o texto original.
  if (typeof document === "undefined") return "pt";
  const mode = savedLanguageMode();
  return mode === "system" ? browserLanguage(navigator.language) : mode;
}

export const language = currentLanguage();

/** A frase em `lang`, com `{0}`, `{1}`… trocados pelos valores. Sem tradução, sai em português. */
export function translate(lang, text, values = []) {
  const phrase = (lang === "en" && Object.hasOwn(EN, text)) ? EN[text] : text;
  return values.length ? phrase.replace(/\{(\d)\}/g, (all, index) => values[index] ?? all) : phrase;
}

export function t(text, ...values) {
  return translate(language, text, values);
}
