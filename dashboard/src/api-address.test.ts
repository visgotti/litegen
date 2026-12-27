import { describe, expect, it } from 'vitest';
import { apiAddress, onlyFromHere, publicAddress } from './api-address';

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
