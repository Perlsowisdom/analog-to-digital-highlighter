package io.github.perlsowisdom.highlighter;

import android.content.Context;

import java.io.InputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.util.Collections;

import ai.onnxruntime.OnnxTensor;
import ai.onnxruntime.OrtEnvironment;
import ai.onnxruntime.OrtSession;

/** The text recognition, with ONNX Runtime. */
public class Recogniser {
    private final OrtEnvironment environment = OrtEnvironment.getEnvironment();
    private final OrtSession session;
    private final String input;

    public Recogniser(Context context) throws Exception {
        byte[] model;
        try (InputStream in = context.getAssets().open("recognise.onnx")) {
            java.io.ByteArrayOutputStream all = new java.io.ByteArrayOutputStream(Math.max(in.available(), 1 << 16));
            byte[] part = new byte[1 << 16];
            for (int n; (n = in.read(part)) > 0; ) all.write(part, 0, n);
            model = all.toByteArray();
        }
        OrtSession.SessionOptions options = new OrtSession.SessionOptions();
        options.setIntraOpNumThreads(Math.max(1, Math.min(4, Runtime.getRuntime().availableProcessors() / 2)));
        session = environment.createSession(model, options);
        input = session.getInputNames().iterator().next();
    }

    public String alphabet() throws Exception {
        return session.getMetadata().getCustomMetadata().get("character");
    }

    /** For each step along the line: the likeliest letter, then how sure it is, as little-endian floats. */
    public byte[] run(byte[] picture, int height, int width) throws Exception {
        ByteBuffer raw = ByteBuffer.allocateDirect(picture.length).order(ByteOrder.LITTLE_ENDIAN);
        raw.put(picture);
        raw.rewind();
        FloatBuffer values = raw.asFloatBuffer();
        try (OnnxTensor in = OnnxTensor.createTensor(environment, values, new long[]{1, 3, height, width});
             OrtSession.Result result = session.run(Collections.singletonMap(input, in))) {
            OnnxTensor out = (OnnxTensor) result.get(0);
            long[] shape = out.getInfo().getShape();
            int steps = (int) shape[1], letters = (int) shape[2];
            FloatBuffer all = out.getFloatBuffer();
            float[] row = new float[letters];
            ByteBuffer answer = ByteBuffer.allocate(steps * 8).order(ByteOrder.LITTLE_ENDIAN);
            for (int s = 0; s < steps; s++) {
                all.get(row);
                int best = 0;
                for (int i = 1; i < letters; i++) if (row[i] > row[best]) best = i;
                answer.putFloat(best).putFloat(row[best]);
            }
            return answer.array();
        }
    }
}
