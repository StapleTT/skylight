import { expect, it, vi } from 'vitest'

vi.mock('../../src_assets/common/assets/web/Navbar.vue', () => ({
  default: { template: '<div />' },
}))
vi.mock('../../src_assets/common/assets/web/fetch_utils', () => ({
  apiFetch: vi.fn(),
}))

import { apiFetch } from '../../src_assets/common/assets/web/fetch_utils'
import Pin from '../../src_assets/common/assets/web/Pin.vue'

it('offers the name a device suggests, but keeps a typed one', () => {
  const ctx = { ...Pin.data(), pendingPairings: [{ id: 'a', suggested_name: 'MacBook' }, { id: 'b', name: 'roth' }] }
  Pin.watch.selectedPairingId.call(ctx, 'b')
  expect(ctx.name).toBe('')
  Pin.watch.selectedPairingId.call(ctx, 'a')
  expect(ctx.name).toBe('MacBook')
  ctx.name = 'Laptop'
  Pin.watch.selectedPairingId.call(ctx, 'a')
  expect(ctx.name).toBe('Laptop')
})

it('sends the code without the space between its halves', async () => {
  apiFetch.mockResolvedValue({ json: async () => ({ status: true }) })
  const ctx = { ...Pin.data(), selectedPairingId: 'a', pin: '1234 5678', name: 'Laptop', i18n: { t: key => key }, loadPendingPairings: vi.fn() }
  await Pin.methods.registerDevice.call(ctx)
  expect(JSON.parse(apiFetch.mock.calls[0][1].body)).toEqual({ pairing_id: 'a', pin: '12345678', name: 'Laptop' })
  expect(ctx.status.type).toBe('success')
})
