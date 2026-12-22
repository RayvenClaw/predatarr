-- What a user may do (SPEC §8.1.2): `admin` everything, `viewer` only watch the NZB library.
ALTER TABLE "user" ADD COLUMN role TEXT NOT NULL DEFAULT 'admin' CHECK (role IN ('admin', 'viewer'));
