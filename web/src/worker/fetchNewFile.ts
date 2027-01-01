const WAITS = [2_000, 5_000, 10_000, 20_000];

/** The host can answer with a server error for a few minutes after it received a new file. */
export async function fetchNewFile(url: string): Promise<Response> {
  for (let attempt = 0; ; attempt++) {
    const response = await fetch(url);
    if (response.ok) return response;
    if (response.status < 500 || attempt === WAITS.length) throw new Error(`HTTP ${response.status} for ${url}`);
    await new Promise(resolve => setTimeout(resolve, WAITS[attempt]));
  }
}
