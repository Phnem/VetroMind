import java.io.IOException;
import java.io.InputStream;
import java.nio.ByteBuffer;
import java.nio.channels.SeekableByteChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.nio.file.attribute.AclEntry;
import java.nio.file.attribute.AclEntryPermission;
import java.nio.file.attribute.AclEntryType;
import java.nio.file.attribute.FileAttribute;
import java.nio.file.attribute.PosixFilePermissions;
import java.security.KeyFactory;
import java.security.KeyPair;
import java.security.KeyPairGenerator;
import java.security.MessageDigest;
import java.security.PrivateKey;
import java.security.Signature;
import java.security.spec.ECGenParameterSpec;
import java.security.spec.PKCS8EncodedKeySpec;
import java.util.Base64;
import java.util.EnumSet;
import java.util.HexFormat;
import java.util.List;
import java.util.Set;

/**
 * Signs the package a silent update installs. Run with the JDK, no build needed:
 *
 * <pre>
 * java tools/SignUpdate.java keygen &lt;private key file&gt;          prints the public key to embed in the app
 * java tools/SignUpdate.java sign &lt;private key file&gt; &lt;tag&gt; &lt;zip&gt;   writes &lt;zip&gt;.sig
 * </pre>
 *
 * The signature covers the release tag as well as the file, so an old signed package cannot be offered again
 * as a newer version. The app checks the same message in UpdateSignature.
 */
public class SignUpdate {
    /** Access for the current user alone, set by the same call that creates the file. */
    private static FileAttribute<?> ownerOnly(Path file) throws IOException {
        if (file.getFileSystem().supportedFileAttributeViews().contains("posix")) {
            return PosixFilePermissions.asFileAttribute(PosixFilePermissions.fromString("rw-------"));
        }
        List<AclEntry> acl = List.of(AclEntry.newBuilder().setType(AclEntryType.ALLOW)
                .setPrincipal(file.getFileSystem().getUserPrincipalLookupService()
                        .lookupPrincipalByName(System.getProperty("user.name")))
                .setPermissions(EnumSet.allOf(AclEntryPermission.class)).build());
        return new FileAttribute<List<AclEntry>>() {
            public String name() { return "acl:acl"; }
            public List<AclEntry> value() { return acl; }
        };
    }

    public static void main(String[] args) throws Exception {
        if (args.length == 2 && args[0].equals("keygen")) {
            KeyPairGenerator generator = KeyPairGenerator.getInstance("EC");
            generator.initialize(new ECGenParameterSpec("secp384r1"));
            KeyPair pair = generator.generateKeyPair();
            // An existing file is never overwritten.
            Path file = Path.of(args[1]);
            try (SeekableByteChannel out = Files.newByteChannel(file,
                    Set.of(StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE), ownerOnly(file))) {
                out.write(ByteBuffer.wrap(Base64.getEncoder().encode(pair.getPrivate().getEncoded())));
            }
            System.out.println(Base64.getEncoder().encodeToString(pair.getPublic().getEncoded()));
        } else if (args.length == 4 && args[0].equals("sign")) {
            byte[] encoded = Base64.getDecoder().decode(Files.readString(Path.of(args[1])).trim());
            PrivateKey key = KeyFactory.getInstance("EC").generatePrivate(new PKCS8EncodedKeySpec(encoded));
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            try (InputStream in = Files.newInputStream(Path.of(args[3]))) {
                byte[] buffer = new byte[1 << 16];
                for (int n; (n = in.read(buffer)) > 0; ) digest.update(buffer, 0, n);
            }
            String message = "vetro-mind\nwindows\n" + args[2] + "\n" + HexFormat.of().formatHex(digest.digest()) + "\n";
            Signature signer = Signature.getInstance("SHA384withECDSA");
            signer.initSign(key);
            signer.update(message.getBytes(StandardCharsets.UTF_8));
            Files.writeString(Path.of(args[3] + ".sig"), Base64.getEncoder().encodeToString(signer.sign()));
        } else {
            System.err.println("usage: keygen <key file> | sign <key file> <tag> <package>");
            System.exit(2);
        }
    }
}
