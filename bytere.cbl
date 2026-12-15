       IDENTIFICATION DIVISION.
       PROGRAM-ID. BYTERE.
      * Byte-level REDEFINES: one alnum member + one numeric member share
      * true storage bytes (zoned decimal / packed decimal per the PIC).
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 A-BYTES     PIC X(7) VALUE X'31323334353637'.
       01 A-SIGNED    PIC S9(5)V99 REDEFINES A-BYTES.
       01 P-BYTES     PIC X(4).
       01 P-PACKED    PIC S9(5)V99 USAGE COMP-3 REDEFINES P-BYTES.
       PROCEDURE DIVISION.
       MAIN.
           DISPLAY A-BYTES
           DISPLAY A-SIGNED
           COMPUTE A-SIGNED = 0 - 12345.67
           DISPLAY A-BYTES
           DISPLAY A-SIGNED
           MOVE "8765432" TO A-BYTES
           DISPLAY A-SIGNED
           MOVE X'3939393939393939' TO A-BYTES
           DISPLAY A-SIGNED
           MOVE X'5A5A5A5A5A5A5A' TO A-BYTES
           DISPLAY A-SIGNED
           MOVE 12345.67 TO P-PACKED
           DISPLAY P-BYTES
           DISPLAY P-PACKED
           COMPUTE P-PACKED = 0 - 12345.67
           DISPLAY P-PACKED
           MOVE X'1234567C' TO P-BYTES
           DISPLAY P-PACKED
           MOVE X'1234567D' TO P-BYTES
           DISPLAY P-PACKED
           STOP RUN.
