// SPDX-License-Identifier: GPL-3.0-or-later
// The choice of the language, and what the user has to know about the settings. The children get the texts in this
// language.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import enDocument from "../../../locales/en/document.ftl?raw";
import enErrors from "../../../locales/en/errors.ftl?raw";
import enPlayback from "../../../locales/en/playback.ftl?raw";
import enSettings from "../../../locales/en/settings.ftl?raw";
import jaDocument from "../../../locales/ja/document.ftl?raw";
import jaErrors from "../../../locales/ja/errors.ftl?raw";
import jaPlayback from "../../../locales/ja/playback.ftl?raw";
import jaSettings from "../../../locales/ja/settings.ftl?raw";
import zhDocument from "../../../locales/zh/document.ftl?raw";
import zhErrors from "../../../locales/zh/errors.ftl?raw";
import zhPlayback from "../../../locales/zh/playback.ftl?raw";
import zhSettings from "../../../locales/zh/settings.ftl?raw";
import type { ShellBridge } from "../../src/generated/protocol/bridge.ts";
import { DEFAULTS, followLanguage, LANGUAGES, languageOf, notice } from "./language.ts";
import type { Choice, Language } from "./language.ts";
import { readTexts } from "./texts.ts";
import type { Texts } from "./texts.ts";

const TEXTS: Record<Language, Texts> = {
  en: readTexts([enErrors, enSettings, enDocument, enPlayback].join("\n")),
  ja: readTexts([jaErrors, jaSettings, jaDocument, jaPlayback].join("\n")),
  zh: readTexts([zhErrors, zhSettings, zhDocument, zhPlayback].join("\n")),
};

export function LanguageSetting({ bridge, children }: { bridge: ShellBridge; children?: (text: Texts) => ReactNode }) {
  const [state, setState] = useState(DEFAULTS);
  const choose = useRef<(choice: Choice) => void>(() => {});
  useEffect(() => {
    const setting = followLanguage(bridge, setState);
    choose.current = setting.choose;
    return setting.stop;
  }, [bridge]);

  const language = languageOf(state.choice, navigator.language);
  const text = TEXTS[language];
  // ADR-0016 item 19: the fonts and the voice of a screen reader follow it.
  useLayoutEffect(() => {
    document.documentElement.lang = language;
  }, [language]);

  return (
    <>
      <div className="actions">
        <label htmlFor="language">{text("settings-language")}</label>
        <select
          id="language"
          value={state.asked ?? state.choice}
          onChange={(event) => choose.current(event.target.value as Choice)}
        >
          <option value="system">{text("settings-language-system")}</option>
          {LANGUAGES.map((each) => (
            <option key={each} value={each} lang={each}>
              {TEXTS[each]("settings-language-name")}
            </option>
          ))}
        </select>
      </div>
      {/* Always there, because a screen reader reads out only what changes in a region that it knows. */}
      <div id="settings-notice" className="notice" role="status">
        {notice(state, text).map((line) => (
          <p key={line}>{line}</p>
        ))}
      </div>
      {children?.(text)}
    </>
  );
}
