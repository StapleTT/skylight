<template>
  <div class="card my-4">
    <div class="card-body">
      <h2>{{ $t('browser_stream.title') }}</h2>
      <p>{{ $t('browser_stream.description') }}</p>
      <div class="row g-3 mb-3">
        <div class="col-md-4">
          <label for="browser_stream_res" class="form-label">{{ $t('browser_stream.resolution') }}</label>
          <select id="browser_stream_res" class="form-select" v-model="res" @change="save('res', res)">
            <option value="">{{ $t('browser_stream.resolution_native') }}</option>
            <option v-for="r in resolutions" :key="r" :value="r">{{ r.replace('x', '×') }}</option>
          </select>
        </div>
        <div class="col-md-4">
          <label for="browser_stream_fps" class="form-label">{{ $t('browser_stream.fps') }}</label>
          <select id="browser_stream_fps" class="form-select" v-model="fps" @change="save('fps', fps)">
            <option v-for="f in ['60', '30', '120']" :key="f" :value="f">{{ f }}</option>
          </select>
        </div>
        <div class="col-md-4">
          <label for="browser_stream_bitrate" class="form-label">{{ $t('browser_stream.bitrate') }}</label>
          <select id="browser_stream_bitrate" class="form-select" v-model="bitrate" @change="save('bitrate', bitrate)">
            <option value="">{{ $t('browser_stream.bitrate_auto') }}</option>
            <option v-for="b in bitrates" :key="b" :value="String(b * 1000)">{{ b }} Mbps</option>
          </select>
        </div>
      </div>
      <a class="btn btn-primary" href="/stream">
        <monitor-play :size="18" class="icon"></monitor-play>
        {{ $t('browser_stream.start') }}
      </a>
      <div class="form-text mt-2">{{ $t('browser_stream.hint') }}</div>
    </div>
  </div>
</template>

<script>
import { MonitorPlay } from '@lucide/vue'

// Presets live in this browser only; the stream page reads the same keys.
const read = (key, fallback = '') => globalThis.localStorage?.getItem(`skylight.${key}`) ?? fallback

export default {
  components: { MonitorPlay },
  data() {
    return {
      res: read('res'),
      fps: read('fps', '60'),
      bitrate: read('bitrate'),
      resolutions: ['1280x720', '1366x768', '1600x900', '1920x1080', '2560x1440', '3840x2160'],
      bitrates: [5, 10, 15, 20, 30, 40, 60],
    }
  },
  methods: {
    save(key, value) {
      if (value) {
        localStorage.setItem(`skylight.${key}`, value)
      } else {
        localStorage.removeItem(`skylight.${key}`)
      }
    },
  },
}
</script>
