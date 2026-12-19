// Which key presses in the send box send.

/** The fields of a `KeyboardEvent` that decide it. */
export interface SendKey {
  key: string;
  shiftKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  metaKey: boolean;
  isComposing: boolean;
  keyCode: number;
}

export interface SendKeyRules {
  /** "Press Enter to send" (the default). */
  enterSends: boolean;
  /** A wide window. With Enter sending, a narrow one (a phone) keeps Enter for new lines. */
  wide: boolean;
  /** A Mac, iPhone or iPad: ⌘ instead of Ctrl. */
  apple: boolean;
}

/**
 * True when `e` sends what is in the box. An Enter that finishes an input
 * method's composition (pinyin) always belongs to the input method.
 *
 * - Enter sends: Enter alone sends on a wide window; Shift+Enter (and every
 *   other combination) is left to the box, which starts a new line.
 * - Enter does not send: Ctrl+Enter (⌘+Enter on Apple devices) sends;
 *   Enter starts a new line.
 */
export function sendsOnKey(e: SendKey, rules: SendKeyRules): boolean {
  if (e.key !== 'Enter' || e.isComposing || e.keyCode === 229) return false;
  if (rules.enterSends) {
    return rules.wide && !e.shiftKey && !e.ctrlKey && !e.altKey && !e.metaKey;
  }
  const primary = rules.apple ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
  return primary && !e.shiftKey && !e.altKey;
}

/** "Ctrl+Enter", or "⌘+Enter" on Apple devices: the keys that send when Enter does not. */
export function sendShortcut(apple: boolean): string {
  return apple ? '⌘+Enter' : 'Ctrl+Enter';
}
