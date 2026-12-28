import { describe, expect, it } from 'vitest';
import { apiAddress, linkAt, linkToGive, onlyFromHere, opensHereOnly, publicAddress } from './api-address';

// What is shown to copy has to work where it is pasted. A gateway that was never
// told its public address names itself by 127.0.0.1, which on anybody else's
// computer is that computer.

const page = (href: string) => new URL(href);

describe('the address of the API', () => {
  it('is the one the gateway names', () => {
    expect(apiAddress('https://gen.example.com/api', 'http://10.1.2.3:4000', page('http://10.1.2.3:4000/keys'))).toBe('https://gen.example.com/api');
    expect(apiAddress('http://127.0.0.1:4000/', 'http://localhost:4000', page('http://localhost:4000/'))).toBe('http://127.0.0.1:4000');
  });

  it('is the one this page calls, where the gateway names none, or one that only its own computer reaches', () => {
    expect(apiAddress(undefined, 'https://app.example.com/api', page('https://app.example.com/'))).toBe('https://app.example.com/api');
    for (const local of ['http://127.0.0.1:4000', 'http://localhost:4000', 'http://[::1]:4000', 'http://0.0.0.0:4000']) {
      expect(apiAddress(local, 'http://10.1.2.3:4000', page('http://10.1.2.3:4000/')), local).toBe('http://10.1.2.3:4000');
    }
  });
});

describe('who can use an address', () => {
  it('tells one that works on the gateway’s own computer alone from the page it is shown on', () => {
    expect(onlyFromHere('http://127.0.0.1:4000/mcp', page('http://10.1.2.3:4000/connect'))).toBe(true);
    expect(onlyFromHere('http://127.0.0.1:4000/mcp', page('http://localhost:4000/connect')), 'the reader is at that computer').toBe(false);
    expect(onlyFromHere('http://10.1.2.3:4000/mcp', page('http://10.1.2.3:4000/connect'))).toBe(false);
    expect(onlyFromHere('not an address', page('http://10.1.2.3:4000/connect'))).toBe(false);
  });

  it('knows the ones no server on the internet reaches', () => {
    for (const address of ['http://gen.example.com/mcp', 'https://localhost/mcp', 'https://127.0.0.1:8443/mcp', 'https://192.168.1.20/mcp', 'https://10.0.0.7/mcp', 'https://172.20.0.4/mcp', 'https://litegen/mcp', 'https://litegen.local/mcp', 'nonsense']) {
      expect(publicAddress(address), address).toBe(false);
    }
    for (const address of ['https://gen.example.com/api/mcp', 'https://172.200.0.4/mcp', 'https://10.example.com/mcp']) expect(publicAddress(address), address).toBe(true);
  });
});

describe('a link to a file that the gateway serves itself', () => {
  const key = 'v1/models3d/assets/litegen/3d/g1/model-1f2e.glb';

  it('is asked for where the page calls the API, its path and its signature as they are', () => {
    // One opened at localhost may not read what is at 127.0.0.1, and another computer finds nothing there.
    for (const here of ['http://localhost:4000', 'http://10.1.2.3:4000']) {
      expect(linkAt(here, `http://127.0.0.1:4000/${key}`, 'http://127.0.0.1:4000')).toBe(`${here}/${key}`);
    }
    // Through the gateway's local port, past the proxy that adds the prefix.
    expect(linkAt('http://localhost:4000', `https://gen.example.com/api/${key}?expires=9&issued=1&signature=ab%2F`, 'https://gen.example.com/api'))
      .toBe(`http://localhost:4000/${key}?expires=9&issued=1&signature=ab%2F`);
    expect(linkAt('http://localhost:4000', 'http://127.0.0.1:4000/v1/generations/g1/assets/0/signed?signature=ab', 'http://127.0.0.1:4000/'))
      .toBe('http://localhost:4000/v1/generations/g1/assets/0/signed?signature=ab');
  });

  it('is any other link’s own: a bucket’s, a CDN’s, a vendor’s, and what is no link', () => {
    const others = [
      'https://bucket.s3.amazonaws.com/v1/models3d/a.glb?X-Amz-Signature=x', 'https://gen.example.com.other.net/v1/a.png', 'https://gen.example.com/cdn/a.png',
      'https://gen.example.com/v1-files/a.png', 'http://gen.example.com/v1/a.png', 'data:image/png;base64,AAAA', 'blob:http://localhost:4000/1d4e', '',
    ];
    for (const link of others) expect(linkAt('http://localhost:4000', link, 'https://gen.example.com'), link).toBe(link);
    expect(linkAt('http://localhost:4000', `http://127.0.0.1:4000/${key}`, undefined), 'the gateway hasn’t said its address').toBe(`http://127.0.0.1:4000/${key}`);
  });
});

describe('a link to hand to somebody else', () => {
  // An invitation's or a password reset's: litegen sends no email.
  const made = 'https://litegen.example.com/invite/tok_abc';
  const given = (from: string, by: string | null | undefined) => linkToGive('/invite/tok_abc', by, page(from));

  it('is the page’s own, since the dashboard can be at another host than the API', () => {
    expect(given('https://dash.example.com/members', made)).toBe('https://dash.example.com/invite/tok_abc');
    expect(given('http://10.1.2.3:4000/members', 'http://127.0.0.1:4000/invite/tok_abc')).toBe('http://10.1.2.3:4000/invite/tok_abc');
    expect(given('https://dash.example.com/members', null)).toBe('https://dash.example.com/invite/tok_abc');
  });

  it('is the gateway’s where the page is open on the gateway’s own computer, and others can reach that', () => {
    for (const from of ['http://localhost:4000/members', 'http://127.0.0.1:4000/members', 'http://[::1]:4000/members']) expect(given(from, made), from).toBe(made);
  });

  it('is one that opens on this computer only where the gateway knows no other, which can be told', () => {
    for (const by of ['http://127.0.0.1:4000/invite/tok_abc', null, undefined, 'nonsense']) {
      expect(given('http://localhost:4000/members', by), String(by)).toBe('http://localhost:4000/invite/tok_abc');
    }
    expect(opensHereOnly('http://localhost:4000/invite/tok_abc')).toBe(true);
    for (const link of [made, 'http://10.1.2.3:4000/invite/tok_abc', 'nonsense']) expect(opensHereOnly(link), link).toBe(false);
  });
});
