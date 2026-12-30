import { expect, it } from "vitest";
import { readZip, writeZip } from "./projectZip";

const data = new TextEncoder().encode("test".repeat(200));
it("round trips compressed and stored files and checks integrity", async () => {
  const files = new Map([
    ["mimop.toml", data],
    ["sub/fw.elf", Uint8Array.of(1, 2)],
  ]);
  const zip = await writeZip(files);
  const opened = await readZip(zip);
  for (const [name, bytes] of files) expect(Array.from(opened.get(name)!)).toEqual(Array.from(bytes));
  await expect(readZip(zip.slice(0, -1))).rejects.toThrow();
  zip[40] ^= 1;
  await expect(readZip(zip)).rejects.toThrow();
});
it("rejects unsafe paths, duplicates, excessive counts, size and expansion", async () => {
  for (const path of ["/x", "C:/a", "../x", "a/../x", "a\\x", "./x", "a//x", "a\0b"]) {
    await expect(writeZip(new Map([[path, data]]))).rejects.toThrow();
  }
  const zip = await writeZip(
    new Map([
      ["a", data],
      ["b", data],
    ]),
  );
  const end = new DataView(zip.buffer);
  const first = end.getUint32(zip.length - 6, true);
  const second = first + 47;
  zip[second + 46] = zip[first + 46];
  zip[end.getUint32(second + 42, true) + 30] = zip[first + 46];
  await expect(readZip(zip)).rejects.toThrow(/duplicate/i);
  for (const [offset, value] of [
    [first + 24, 20 << 20],
    [first + 24, 100000],
    [zip.length - 12, 300],
  ]) {
    const bad = zip.slice();
    new DataView(bad.buffer).setUint32(offset, value, true);
    await expect(readZip(bad)).rejects.toThrow();
  }
});

it("checks names and declared limits before expanding an entry", async () => {
  const zip = await writeZip(new Map([["safe", data]]));
  const directory = new DataView(zip.buffer).getUint32(zip.length - 6, true);
  for (const unsafe of ["../x", "/abc", "C:/x", "a\\bc"]) {
    const bad = zip.slice();
    for (const index of [30, directory + 46]) bad.set(new TextEncoder().encode(unsafe), index);
    await expect(readZip(bad)).rejects.toThrow(/path/);
  }
  const bomb = zip.slice();
  new DataView(bomb.buffer).setUint32(directory + 24, 100000, true);
  await expect(readZip(bomb)).rejects.toThrow(/ratio/);
  const tooMany = zip.slice();
  new DataView(tooMany.buffer).setUint32(zip.length - 14, 0x00210021, true);
  await expect(readZip(tooMany)).rejects.toThrow();
  const large = new Uint8Array(8 * 1024 * 1024);
  await expect(
    writeZip(
      new Map([
        ["a", large],
        ["b", large],
        ["c", data],
      ]),
    ),
  ).rejects.toThrow(/large/);
});
