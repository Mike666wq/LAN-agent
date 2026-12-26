#!/usr/bin/python3
"""Observe the active local mixed port. No credentials or controller access."""
import os
import sys
import time
import pycurl as curl


def check(client, phase):
    try:
        client.perform()
        status = client.getinfo(curl.RESPONSE_CODE)
        h2 = client.getinfo(curl.INFO_HTTP_VERSION) == curl.CURL_HTTP_VERSION_2_0
        fresh = bool(client.getinfo(curl.NUM_CONNECTS))
        ms = round(client.getinfo(curl.STARTTRANSFER_TIME) * 1000)
        print(f'{phase} status={status} h2={h2} fresh={fresh} first_byte_ms={ms}', flush=True)
        return h2 and status in (200, 404)
    except curl.error as exc:
        print(f'{phase} curl_error={exc.args[0]}', flush=True)
        return False


def main():
    client = curl.Curl()
    client.setopt(curl.URL, 'https://robinfrontend-pa.googleapis.com/')
    client.setopt(curl.PROXY, 'http://127.0.0.1:' + str(int(os.getenv('MIXED_PORT', '7897'))))
    client.setopt(curl.NOPROXY, '')
    client.setopt(curl.HTTP_VERSION, curl.CURL_HTTP_VERSION_2_0)
    client.setopt(curl.MAXAGE_CONN, 600)
    client.setopt(curl.TIMEOUT, 12)
    client.setopt(curl.WRITEFUNCTION, len)
    try:
        if not check(client, 'initial'):
            return 1
        time.sleep(282)
        if not check(client, 'after_idle'):
            time.sleep(2)
            check(client, 'retry')
            return 1
        return 0 if check(client, 'immediate') else 1
    finally:
        client.close()


if __name__ == '__main__':
    sys.exit(main())
