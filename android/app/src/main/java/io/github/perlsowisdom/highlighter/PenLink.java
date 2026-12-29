package io.github.perlsowisdom.highlighter;

import android.Manifest;
import android.annotation.SuppressLint;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothGatt;
import android.bluetooth.BluetoothGattCallback;
import android.bluetooth.BluetoothGattCharacteristic;
import android.bluetooth.BluetoothGattDescriptor;
import android.bluetooth.BluetoothGattService;
import android.bluetooth.BluetoothManager;
import android.bluetooth.BluetoothProfile;
import android.bluetooth.le.BluetoothLeScanner;
import android.bluetooth.le.ScanCallback;
import android.bluetooth.le.ScanResult;
import android.bluetooth.le.ScanSettings;
import android.content.Context;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.ParcelUuid;

import com.chaquo.python.PyObject;

import java.util.List;
import java.util.UUID;

/** The Bluetooth connection to the pen. Everything happens on one thread of its own. */
@SuppressLint("MissingPermission")          // allowed() looks first
public class PenLink {
    private static final UUID SETTINGS = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb");
    private static final long LOOK_FOR = 12_000, TRY_AGAIN = 3_000, CONNECT_WITHIN = 20_000;

    private final Context context;
    private final PyObject pen;             // take(bytes) and tell(state, why)
    private final UUID service, fromPen;
    private final String notFound;
    private final Handler thread;
    private boolean wanted;
    private BluetoothLeScanner scanner;
    private BluetoothGatt connection;

    public PenLink(Context context, PyObject pen, String service, String fromPen, String notFound) {
        this.context = context;
        this.pen = pen;
        this.service = UUID.fromString(service);
        this.fromPen = UUID.fromString(fromPen);
        this.notFound = notFound;
        HandlerThread own = new HandlerThread("pen");
        own.start();
        thread = new Handler(own.getLooper());
    }

    static String[] permissions() {
        return Build.VERSION.SDK_INT >= 31
                ? new String[]{Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT}
                : new String[]{Manifest.permission.ACCESS_FINE_LOCATION};
    }

    static boolean allowed(Context context) {
        for (String p : permissions())
            if (context.checkSelfPermission(p) != PackageManager.PERMISSION_GRANTED) return false;
        return true;
    }

    public void start() {
        thread.post(() -> {
            wanted = true;
            look();
        });
    }

    public void stop() {
        thread.post(() -> {
            wanted = false;
            letGo();
        });
    }

    private void tell(String state, String why) {
        if (wanted) pen.callAttr("tell", state, why);
    }

    private void letGo() {
        thread.removeCallbacksAndMessages(null);
        if (scanner != null) {
            try {
                scanner.stopScan(found);
            } catch (RuntimeException ignored) {        // Bluetooth went off meanwhile
            }
            scanner = null;
        }
        if (connection != null) {
            connection.disconnect();
            connection.close();
            connection = null;
        }
    }

    private void again(String why, long after) {
        letGo();
        tell("looking", why);
        if (wanted) thread.postDelayed(this::look, after);
    }

    private void look() {
        if (!wanted) return;
        letGo();
        if (!allowed(context)) {
            again("Allow Bluetooth for this app when Android asks, or in Android's settings for the app.", TRY_AGAIN);
            return;
        }
        BluetoothAdapter adapter = context.getSystemService(BluetoothManager.class).getAdapter();
        if (adapter == null) {
            again("This device has no Bluetooth.", 60_000);
            return;
        }
        scanner = adapter.isEnabled() ? adapter.getBluetoothLeScanner() : null;
        if (scanner == null) {
            again("Bluetooth is off on this phone. Turn it on.", TRY_AGAIN);
            return;
        }
        scanner.startScan(null, new ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build(), found);
        // Android allows five searches in half a minute, so there is a pause between them.
        thread.postDelayed(() -> again(notFound, TRY_AGAIN), LOOK_FOR);
    }

    private final ScanCallback found = new ScanCallback() {
        @Override public void onScanResult(int type, ScanResult result) {
            String name = result.getScanRecord() == null ? null : result.getScanRecord().getDeviceName();
            if (name == null) name = result.getDevice().getName();
            List<ParcelUuid> offers = result.getScanRecord() == null ? null : result.getScanRecord().getServiceUuids();
            if (offers != null && offers.contains(new ParcelUuid(service))
                    || name != null && name.toLowerCase().contains("scanmarker")) {
                BluetoothDevice device = result.getDevice();
                thread.post(() -> connect(device));
            }
        }

        @Override public void onScanFailed(int code) {
            thread.post(() -> again("The search for the pen failed (" + code + "). Trying again.", 10_000));
        }
    };

    private void connect(BluetoothDevice device) {
        if (!wanted || connection != null || scanner == null) return;
        letGo();
        connection = device.connectGatt(context, false, talk, BluetoothDevice.TRANSPORT_LE,
                BluetoothDevice.PHY_LE_1M_MASK, thread);
        thread.postDelayed(() -> again("The pen didn't answer. Trying again.", TRY_AGAIN), CONNECT_WITHIN);
    }

    private final BluetoothGattCallback talk = new BluetoothGattCallback() {
        @Override public void onConnectionStateChange(BluetoothGatt gatt, int status, int state) {
            if (gatt != connection) return;
            if (state == BluetoothProfile.STATE_CONNECTED) {
                gatt.requestConnectionPriority(BluetoothGatt.CONNECTION_PRIORITY_HIGH);
                gatt.discoverServices();
            } else if (state == BluetoothProfile.STATE_DISCONNECTED) {
                again("The pen disconnected. Turn it on to go on.", TRY_AGAIN);
            }
        }

        @Override public void onServicesDiscovered(BluetoothGatt gatt, int status) {
            if (gatt != connection) return;
            BluetoothGattService offered = gatt.getService(service);
            BluetoothGattCharacteristic source = offered == null ? null : offered.getCharacteristic(fromPen);
            BluetoothGattDescriptor settings = source == null ? null : source.getDescriptor(SETTINGS);
            if (settings == null) {
                again("That pen doesn't work the way a Scanmarker Air does.", 10_000);
                return;
            }
            gatt.setCharacteristicNotification(source, true);
            boolean indicate = (source.getProperties() & BluetoothGattCharacteristic.PROPERTY_NOTIFY) == 0;
            settings.setValue(indicate ? BluetoothGattDescriptor.ENABLE_INDICATION_VALUE
                    : BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE);
            gatt.writeDescriptor(settings);
        }

        @Override public void onDescriptorWrite(BluetoothGatt gatt, BluetoothGattDescriptor d, int status) {
            if (gatt != connection) return;
            if (status != BluetoothGatt.GATT_SUCCESS) {
                again("The connection to the pen failed (" + status + "). Trying again.", TRY_AGAIN);
                return;
            }
            thread.removeCallbacksAndMessages(null);
            tell("connected", "");
        }

        @Override public void onCharacteristicChanged(BluetoothGatt gatt, BluetoothGattCharacteristic c) {
            if (gatt == connection && fromPen.equals(c.getUuid())) pen.callAttr("take", (Object) c.getValue());
        }
    };
}
