       IDENTIFICATION DIVISION.
       PROGRAM-ID. STOREFIT.
      * A store fits the value to the receiving PICTURE (cobolverse/ferrobol#2):
      * decimal places the field lacks are truncated, as are high-order
      * integer digits it cannot hold. ROUNDED still rounds first.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 A        PIC 9(9) VALUE 7.
       01 Q        PIC 9(9) VALUE 0.
       01 R        PIC 9(9) VALUE 0.
       01 P        PIC 9(3)V99 VALUE 2.25.
       01 D1       PIC 9(3)V9 VALUE 0.
       01 D2       PIC 99 VALUE 0.
       01 S        PIC S9(3)V9 VALUE 0.
       01 T.
           05 TE   PIC 9 OCCURS 2.
       01 I        PIC 9 VALUE 1.
       PROCEDURE DIVISION.
       MAIN-PARA.
           COMPUTE Q = A / 2
           COMPUTE R = A - Q * 2
           DISPLAY "Q " Q " R " R
           COMPUTE R = A - (A / 2) * 2
           DISPLAY "R2 " R
           COMPUTE D1 = P
           DISPLAY "D1 " D1
           COMPUTE D1 ROUNDED = P
           DISPLAY "D1R " D1
           MOVE 1234 TO D2
           DISPLAY "D2 " D2
           ADD 99 TO D2
           DISPLAY "D2+ " D2
           MOVE "567" TO D2
           DISPLAY "D2S " D2
           COMPUTE S = 0 - 1234.56
           DISPLAY "S " S
           MOVE 37 TO TE(I)
           DISPLAY "TE " TE(I)
           DIVIDE 10 BY 4 GIVING Q
           DISPLAY "DIV " Q
           STOP RUN.
