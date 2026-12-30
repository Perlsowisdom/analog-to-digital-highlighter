package io.github.perlsowisdom.highlighter;

/** The part that the phone shares with the computer. It is in Rust: core/ and android/native. */
final class Core {
    static {
        System.loadLibrary("highlighter_android");
    }

    private Core() {}

    /** Starts it, and gives the address of the app's page. */
    static native String open(PenLink link, Secrets secrets, String folder, String libraries, boolean store);

    /** Loads the text recognition. */
    static native void ready(String libraries, byte[] model);

    /** What arrives from the pen. */
    static native void take(byte[] data);

    /** How the connection to the pen is: looking or connected. */
    static native void tell(String state, String why);
}
