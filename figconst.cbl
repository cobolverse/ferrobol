       IDENTIFICATION DIVISION.
       PROGRAM-ID. FIGCONST.
      * Figurative constants take the length of what they meet: MOVE
      * HIGH-VALUE fills the whole receiver, and a comparison pads to
      * the other side. Singular and plural spellings are the same.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 A PIC X(4) VALUE LOW-VALUE.
       01 B PIC X(20) VALUE SPACES.
       01 C PIC X(12) VALUE HIGH-VALUES.
       01 T PIC 9(3) VALUE 0.
       01 TBL.
          05 E PIC 9(3) OCCURS 3 TIMES INDEXED BY IX.
       PROCEDURE DIVISION.
           IF A = LOW-VALUES DISPLAY "A low".
           MOVE HIGH-VALUE TO A B.
           IF A = HIGH-VALUES DISPLAY "A high".
           IF B = HIGH-VALUE DISPLAY "B high".
           IF C = HIGH-VALUE DISPLAY "C high".
           MOVE SPACE TO B.
           IF B = SPACES DISPLAY "B spaces".
           MOVE ALL "-" TO B.
           DISPLAY "[" B "]".
           MOVE ZERO TO A.
           DISPLAY "[" A "]".
           SET IX TO 1.
           MOVE 7 TO E(IX).
           SET IX UP BY 2.
           MOVE 9 TO E(IX).
           DISPLAY E(1) " " E(2) " " E(3).
           STOP RUN.
