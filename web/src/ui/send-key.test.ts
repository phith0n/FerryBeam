import { describe, expect, it } from 'vitest';
import { sendShortcut, sendsOnKey, type SendKey, type SendKeyRules } from './send-key';

function key(init: Partial<SendKey> = {}): SendKey {
  return {
    key: 'Enter',
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
    isComposing: false,
    keyCode: 13,
    ...init,
  };
}

const enterSends: SendKeyRules = { enterSends: true, wide: true, apple: false };
const ctrlSends: SendKeyRules = { enterSends: false, wide: true, apple: false };

describe('send key', () => {
  it('with Enter sending (the default): Enter sends, Shift+Enter is a new line', () => {
    expect(sendsOnKey(key(), enterSends)).toBe(true);
    expect(sendsOnKey(key({ shiftKey: true }), enterSends)).toBe(false);
    expect(sendsOnKey(key({ ctrlKey: true }), enterSends)).toBe(false);
    expect(sendsOnKey(key({ altKey: true }), enterSends)).toBe(false);
    expect(sendsOnKey(key({ metaKey: true }), enterSends)).toBe(false);
    expect(sendsOnKey(key({ key: 'a', keyCode: 65 }), enterSends)).toBe(false);
  });

  it('with Enter sending, a narrow window keeps Enter for new lines', () => {
    expect(sendsOnKey(key(), { ...enterSends, wide: false })).toBe(false);
  });

  it('with Enter not sending: Ctrl+Enter sends, Enter is a new line', () => {
    expect(sendsOnKey(key(), ctrlSends)).toBe(false);
    expect(sendsOnKey(key({ ctrlKey: true }), ctrlSends)).toBe(true);
    expect(sendsOnKey(key({ ctrlKey: true }), { ...ctrlSends, wide: false })).toBe(true);
    expect(sendsOnKey(key({ metaKey: true }), ctrlSends)).toBe(false);
    expect(sendsOnKey(key({ ctrlKey: true, shiftKey: true }), ctrlSends)).toBe(false);
    expect(sendsOnKey(key({ ctrlKey: true, altKey: true }), ctrlSends)).toBe(false);
    expect(sendsOnKey(key({ shiftKey: true }), ctrlSends)).toBe(false);
  });

  it('on a Mac, ⌘+Enter sends instead of Ctrl+Enter', () => {
    const mac = { ...ctrlSends, apple: true };
    expect(sendsOnKey(key({ metaKey: true }), mac)).toBe(true);
    expect(sendsOnKey(key({ ctrlKey: true }), mac)).toBe(false);
    expect(sendsOnKey(key({ ctrlKey: true, metaKey: true }), mac)).toBe(false);
    expect(sendShortcut(true)).toBe('⌘+Enter');
    expect(sendShortcut(false)).toBe('Ctrl+Enter');
  });

  it('leaves Enter to an input method that is composing', () => {
    for (const rules of [enterSends, ctrlSends, { ...ctrlSends, apple: true }]) {
      const modifiers = rules.enterSends ? {} : rules.apple ? { metaKey: true } : { ctrlKey: true };
      expect(sendsOnKey(key({ ...modifiers, isComposing: true }), rules)).toBe(false);
      // Safari reports the composition-ending Enter as keyCode 229 only.
      expect(sendsOnKey(key({ ...modifiers, keyCode: 229 }), rules)).toBe(false);
      expect(sendsOnKey(key(modifiers), rules)).toBe(true);
    }
  });
});
