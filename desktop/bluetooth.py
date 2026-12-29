"""The connection to the pen on a computer, with Bleak."""

import asyncio
import threading

import pen


class Link:
    def __init__(self, the_pen: pen.Pen):
        self.pen = the_pen
        self.thread: threading.Thread | None = None

    def start(self) -> None:
        if not (self.thread and self.thread.is_alive()):
            self.thread = threading.Thread(target=lambda: asyncio.run(self.run()), daemon=True)
            self.thread.start()

    def stop(self) -> None:
        pass                    # run() sees that the pen is no longer wanted

    async def run(self) -> None:
        from bleak import BleakClient, BleakScanner
        from bleak.exc import BleakError

        def ours(device, advert) -> bool:
            name = (device.name or advert.local_name or "").lower()
            return pen.SERVICE in [u.lower() for u in advert.service_uuids] or "scanmarker" in name

        while self.pen.wanted:
            try:
                device = await BleakScanner.find_device_by_filter(ours, timeout=10)
                if not device:
                    self.tell("looking", pen.NOT_FOUND)
                    continue
                async with BleakClient(device) as client:
                    await client.start_notify(pen.FROM_PEN, lambda _, data: self.pen.take(data))
                    self.tell("connected")
                    while self.pen.wanted and client.is_connected:
                        await asyncio.sleep(0.3)
                self.tell("looking", "The pen disconnected. Turn it on to go on.")
            except (BleakError, OSError, asyncio.TimeoutError) as e:
                text = str(e) or type(e).__name__
                self.tell("looking", "Bluetooth is off on this computer. Turn it on in Windows Settings."
                          if "off" in text.lower() or "adapter" in text.lower()
                          else f"The connection to the pen failed ({text[:120]}). Trying again.")
                await asyncio.sleep(3)

    def tell(self, state: str, why: str = "") -> None:
        if self.pen.wanted:
            self.pen.tell(state, why)
