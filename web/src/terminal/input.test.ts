import { Terminal } from "@xterm/xterm";
import { expect, it, vi } from "vitest";
import { connectInput } from "./input";

it("forwards user data, including pasted response-like text, but suppresses CPR and DA", async () => {
  const term = new Terminal();
  const send = vi.fn();
  const all = vi.fn();
  term.onData(all);
  connectInput(term, send);
  await new Promise<void>(done => term.write("\x1b[6n\x1b[c", done));
  expect(all).toHaveBeenCalledTimes(2);
  expect(send).not.toHaveBeenCalled();
  term.input("\x1b[1;1Rあ\r\x7f\x1b[A", true);
  expect(new TextDecoder().decode(send.mock.calls[0][0])).toBe("\x1b[1;1Rあ\r\x7f\x1b[A");
  term.options.disableStdin = true;
  term.input("blocked", true);
  expect(send).toHaveBeenCalledTimes(1);
  term.dispose();
});

it("renders UTF-8 split across writes and interprets control sequences", async () => {
  const term = new Terminal();
  const write = (data: Uint8Array | string) => new Promise<void>(done => term.write(data, done));
  await write("old\x1b[2J\x1b[Habc\rX\bY\x1b[2;1H\x1b[31m");
  await write(Uint8Array.of(227));
  await write(Uint8Array.of(129, 130));
  expect(term.buffer.active.getLine(0)?.translateToString(true)).toBe("Ybc");
  expect(term.buffer.active.getLine(1)?.translateToString(true)).toBe("あ");
  expect(term.buffer.active.getLine(1)?.getCell(0)?.getFgColor()).toBe(1);
  term.dispose();
});
