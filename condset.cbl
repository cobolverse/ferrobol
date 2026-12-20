       IDENTIFICATION DIVISION.
       PROGRAM-ID. CONDSET.
      * SET condition TO TRUE, INSPECT CONVERTING, and arithmetic on
      * either side of a comparison.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 FLAG                   PIC 9 VALUE 0.
          88 IS-ON               VALUE 1.
          88 IS-OFF              VALUE 0.
       01 STATE-X                PIC X(4) VALUE "IDLE".
          88 STATE-RUN           VALUE "RUN".
       01 HN                     PIC X(17) VALUE "accept-Additions:".
       01 SWAP                   PIC X(6) VALUE "a-b_c ".
       01 BLEN                   PIC 9(4) VALUE 995.
       01 MV                     PIC 9(4) VALUE 5.
       PROCEDURE DIVISION.
           SET IS-ON TO TRUE
           SET STATE-RUN TO TRUE
           DISPLAY FLAG "[" STATE-X "]"
           IF IS-ON AND STATE-RUN
               DISPLAY "on and running"
           END-IF
           SET IS-OFF TO TRUE
           DISPLAY FLAG
           INSPECT HN CONVERTING "abcdefghijklmnopqrstuvwxyz"
                              TO "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
           DISPLAY HN
           INSPECT SWAP CONVERTING "-_ " TO ".:*"
           DISPLAY SWAP
           IF BLEN + MV <= 1000
               DISPLAY "fits"
           END-IF
           ADD 1 TO MV
           IF BLEN + MV <= 1000
               DISPLAY "fits"
           ELSE
               DISPLAY "too long"
           END-IF
           IF 2 * MV = BLEN - 983
               DISPLAY "both sides"
           END-IF
           IF NOT (MV - 1 > 5)
               DISPLAY "not more"
           END-IF
           STOP RUN.
