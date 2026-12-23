import { mount } from '@vue/test-utils'
import { afterEach, describe, expect, it } from 'vitest'

import BrowserStreamCard from '../../src_assets/common/assets/web/BrowserStreamCard.vue'
import { chunkText, videoPosition, CLIP_CHUNK } from '../../src_assets/common/assets/web/stream/input.js'
import { vkFor, VK } from '../../src_assets/common/assets/web/stream/keymap.js'
import { preferStereo, sessionRequest, storedSettings, usableHeight } from '../../src_assets/common/assets/web/stream/settings.js'
import { avcCodec } from '../../src_assets/common/assets/web/stream/wsstream.js'

describe('stream settings', () => {
  it('prefers URL overrides over saved presets', () => {
    const storage = new Map([['skylight.res', '1920x1080'], ['skylight.fps', '30']])
    const settings = storedSettings(new URLSearchParams('fps=120'), { getItem: (k) => storage.get(k) ?? null })
    expect(settings).toEqual({ res: '1920x1080', fps: '120', bitrate: '' })
  })

  it('matches the screen in device pixels without a fixed resolution', () => {
    const request = sessionRequest({
      clientID: 'tab', resumeOnly: true, sdp: 'v=0',
      settings: { res: '', fps: '', bitrate: '' },
      screen: { width: 1366, height: 768 }, dpr: 1.5,
    })
    expect(request).toEqual({ client_id: 'tab', resume_only: true, sdp: 'v=0', width: 2049, height: 1152, fps: 60, bitrate_kbps: 0, scale: 1.5 })
  })

  it('leaves out the strip beside a MacBook notch', () => {
    // 14" Pro, 16" Pro, 13" Air and 15" Air at their default scales.
    for (const [width, height, usable] of [[1512, 982, 945], [1728, 1117, 1080], [1470, 956, 918.75], [1710, 1107, 1068.75]]) {
      expect(usableHeight({ width, height })).toBe(usable)
    }
    const request = sessionRequest({
      clientID: 'tab', resumeOnly: false, sdp: '',
      settings: { res: '', fps: '', bitrate: '' },
      screen: { width: 1512, height: 982 }, dpr: 2,
    })
    expect(request).toMatchObject({ width: 3024, height: 1890, scale: 2 })
  })

  it('keeps the full height of other screens', () => {
    // 16:9, 16:10, 3:2, iPad mini and a portrait monitor.
    for (const [width, height] of [[1920, 1080], [1440, 900], [1500, 1000], [1133, 744], [1080, 1920]]) {
      expect(usableHeight({ width, height })).toBe(height)
    }
  })

  it('uses a fixed resolution, frame rate and bitrate', () => {
    const request = sessionRequest({
      clientID: 'tab', resumeOnly: false, sdp: '',
      settings: { res: '1280x720', fps: '30', bitrate: '8000' },
      screen: { width: 1600, height: 900 }, dpr: 2,
    })
    expect(request).toMatchObject({ width: 1280, height: 720, fps: 30, bitrate_kbps: 8000, scale: 0.8 })
  })

  it('asks for stereo Opus once', () => {
    const sdp = 'a=fmtp:111 minptime=10;useinbandfec=1\r\na=fmtp:112 minptime=10;useinbandfec=1;stereo=1\r\n'
    expect(preferStereo(sdp)).toBe('a=fmtp:111 minptime=10;useinbandfec=1;stereo=1\r\na=fmtp:112 minptime=10;useinbandfec=1;stereo=1\r\n')
  })
})

describe('stream input', () => {
  it('chunks clipboard text without splitting surrogate pairs', () => {
    expect(chunkText('')).toEqual([])
    expect(chunkText('abcd', 2)).toEqual(['ab', 'cd'])
    expect(chunkText('a😀b', 2)).toEqual(['a', '😀', 'b'])
    expect(chunkText('x'.repeat(CLIP_CHUNK + 1)).map((c) => c.length)).toEqual([CLIP_CHUNK, 1])
  })

  it('maps pointer positions into the letterboxed video', () => {
    const video = { videoWidth: 1920, videoHeight: 1080, getBoundingClientRect: () => ({ left: 0, top: 0, width: 1000, height: 1000 }) }
    // 1000 px wide shows 1920 px; the picture is 562.5 px tall, centred.
    expect(videoPosition(video, 500, 500)).toEqual({ x: 960, y: 540, w: 1920, h: 1080 })
    expect(videoPosition(video, -10, 0)).toEqual({ x: 0, y: 0, w: 1920, h: 1080 })
    expect(videoPosition(video, 2000, 2000)).toEqual({ x: 1919, y: 1079, w: 1920, h: 1080 })
    expect(videoPosition({ videoWidth: 0, videoHeight: 0 }, 0, 0)).toBeNull()
  })

  it('maps physical keys to Windows virtual keys', () => {
    expect(vkFor('KeyA')).toBe(0x41)
    expect(vkFor('Digit0')).toBe(0x30)
    expect(vkFor('Numpad9')).toBe(0x69)
    expect(vkFor('F12')).toBe(0x7b)
    expect(vkFor('ControlLeft')).toBe(VK.LControl)
    expect(vkFor('AudioVolumeUp')).toBeUndefined()
  })
})

describe('WebSocket stream', () => {
  it('reads the codec string from an Annex B SPS', () => {
    expect(avcCodec(new Uint8Array([0, 0, 0, 1, 0x67, 0x64, 0x00, 0x1f, 0xac]))).toBe('avc1.64001f')
    expect(avcCodec(new Uint8Array([0, 0, 1, 0x65, 1, 2, 3]))).toBe('')
    expect(avcCodec(new Uint8Array([0, 0, 1, 0x67, 0x64]))).toBe('')
  })
})

describe('BrowserStreamCard', () => {
  afterEach(() => localStorage.clear())

  it('saves presets in this browser', async () => {
    localStorage.setItem('skylight.fps', '120')
    const wrapper = mount(BrowserStreamCard, { global: { mocks: { $t: (k) => k }, stubs: { MonitorPlay: true } } })
    expect(wrapper.find('#browser_stream_fps').element.value).toBe('120')
    expect(wrapper.find('a').attributes('href')).toBe('/stream')

    await wrapper.find('#browser_stream_res').setValue('1920x1080')
    expect(localStorage.getItem('skylight.res')).toBe('1920x1080')
    await wrapper.find('#browser_stream_res').setValue('')
    expect(localStorage.getItem('skylight.res')).toBeNull()
  })
})
